-- What this models, for tools/formal/anchors.mjs (which lists stale models):
-- @models web/netplay.js: rbConnect rbSendOurState rbAskMismatch rbMismatchAnswer rbSendOurRom rbHoldRemoteRom rbTryInit rbMessage
-- @models rust/crates/dingbat-desktop/src/online_link.rs: send_our_state answer_mismatch send_our_rom answer_rom try_init rb_message
-- (ios/Dingbat/Sources/NetLink.swift sendOurState / answerMismatch / holdRemoteRom / rbMessage is the same protocol, method for method.)

/-
# What crosses before the player says yes (web/netplay.js rbConnect ... rbTryInit; iOS NetLink; desktop online_link.rs)

Two players on one code each send a HELLO naming their game. Same game: each
sends the other its state (RB_STATE_BEGIN/CHUNK) and both boot. Different
games: each player is asked ("Your friend is playing …"), and only after the
yes do the games cross (RB_HAVE_ROM / RB_NEED_ROM / RB_ROM_BEGIN/CHUNK) and
the friend's game is kept for next time.

Anyone can type the code, so the friend here is any peer at all: every one
of its messages may arrive at any moment, in any order, any number of times.
Only this side ("us") runs the code; its state is the model's.

## What is modelled

* Our session's flags (`rb`): the friend's HELLO's verdict (`peer`: none yet,
  same game or not) and whether it names its whole ROM (`named`), the
  question (`asked`, the code's `needRom`/`mismatchAsked`), the yes (`ok`),
  the friend's ROM wanted before the yes (`romWanted`), our ROM's send begun
  (`romStarted`, which a HAVE_ROM also sets), the friend's state in hand,
  its ROM arriving (`romIn`) and complete (`romDone`), held for next time
  (`held`), the session's cores built (`inited`), the session over (`ended`).
* Ghosts, what went out on the wire: `stateOut` (our state), `romOut` (our
  ROM's bytes).
* The friend's messages: `hello same named`, a whole state, a ROM's begin,
  its last chunk, NEED_ROM, HAVE_ROM. The player: `yes`, `no`.

## Abstractions

* A state or a ROM is one message: its chunks are the code's bookkeeping.
  A corrupt ROM ends the session (`netFail`); that is `no`'s outcome too.
* Whether the friend's game is ours is the HELLO's verdict (`rbSameRom` of
  the identities, or the first-1 MB hash for an older friend).
* After `ended` the session is gone (`net.rb` null): nothing more happens.

`Cfg` selects two parts of the protocol. `holdState`: our state waits for
the friend's same-game HELLO or the player's yes (since this model was
written; before, it went with our HELLO). `gate`: one HELLO per session, and
a ROM only from a friend whose game differs, and only one (d2ca419e1).

## Results

Proved for the code (`code`), under every order of anything the friend
sends: our state goes only to a friend whose HELLO named our own game and
was never asked about, or after the yes (`state_waits`); our ROM only after
the yes, and only to a friend on another game (`rom_waits`); nothing of the
friend's is kept, or booted in place of our game, without the yes
(`held_waits`, `boots_waits`); the friend's verdict never changes once
given (`verdict_fixed`); a ROM is taken only from a friend asked about
(`rom_in_waits`). Both kinds of pair still link (`links_same`,
`links_different`).

Refuted: before (`before`), a stranger who types the code is sent the
player's state, though the player then says no (`bug_state_before_yes`);
and without the one-HELLO gate a second, same-game HELLO after the
question would release the state with no yes (`bug_second_hello_sends_state`).
-/
namespace WebState.LinkConsent

structure Cfg where
  holdState : Bool
  gate : Bool
deriving DecidableEq, Repr

/-- The code. -/
def code : Cfg := ⟨true, true⟩
/-- 2f1df2f81: the state went with the HELLO. -/
def before : Cfg := ⟨false, true⟩
/-- The state held, but a second HELLO taken. -/
def noGate : Cfg := ⟨true, false⟩

structure State where
  peer : Option Bool := none
  named : Bool := false
  asked : Bool := false
  ok : Bool := false
  romWanted : Bool := false
  romStarted : Bool := false
  stateIn : Bool := false
  romIn : Bool := false
  romDone : Bool := false
  held : Bool := false
  inited : Bool := false
  ended : Bool := false
  stateOut : Bool := false
  romOut : Bool := false
deriving DecidableEq, Repr

inductive Event where
  | hello (same named : Bool)
  | state
  | romBegin
  | romEnd
  | needRom
  | haveRom
  | yes
  | no
deriving DecidableEq, Repr

/-- rbConnect: the HELLO goes; before, the state with it. -/
def init (cfg : Cfg) : State := { stateOut := !cfg.holdState }

/-- rbSendOurState (rb.stateSent makes it once). -/
def sendState (s : State) : State := { s with stateOut := true }

/-- rbSendOurRom (rb.romSendStarted makes it once). -/
def sendRom (s : State) : State :=
  if s.romStarted then s else { s with romStarted := true, romOut := true }

/-- rbHoldRemoteRom: only after the yes, only a ROM the friend named. -/
def hold (s : State) : State :=
  if s.ok && s.romDone && s.named && !s.held then { s with held := true } else s

/-- rbTryInit: the friend's HELLO and state in hand, and for another game its
ROM and the yes. -/
def tryInit (s : State) : State :=
  if !s.inited && s.peer.isSome && s.stateIn && (!s.asked || (s.romDone && s.ok))
  then { s with inited := true } else s

/-- rbAskMismatch / its HELLO's same-game branch. -/
def onHello (cfg : Cfg) (same named : Bool) (s : State) : State :=
  if cfg.gate && s.peer.isSome then s
  else
    let s := { s with peer := some same, named := named }
    if !same then (if s.asked then s else { s with asked := true })
    else if cfg.holdState then sendState s else s

/-- A friend that names its whole ROM is told whether we have it (no
bytes); an older one is sent ours. -/
def answerRom (s : State) : State := if s.named then s else sendRom s

/-- The friend asked for ours before the yes. -/
def sendWanted (s : State) : State := if s.romWanted then sendRom s else s

/-- rbMismatchAnswer(true). -/
def onYes (s : State) : State :=
  if !s.asked || s.ok then s
  else tryInit (sendWanted (answerRom (hold (sendState { s with ok := true }))))

def stepLive (cfg : Cfg) (s : State) : Event → State
  | .hello same named => tryInit (onHello cfg same named s)
  | .state => tryInit { s with stateIn := true }
  | .romBegin =>
      if cfg.gate && (!s.asked || s.romIn) then s else { s with romIn := true }
  | .romEnd =>
      if s.romIn && !s.romDone then tryInit (hold { s with romDone := true }) else s
  | .needRom => if s.ok then sendRom s else { s with romWanted := true }
  | .haveRom => { s with romStarted := true }
  | .yes => onYes s
  | .no => if !s.asked || s.ok then s else { s with ended := true }

/-- A session that is over takes nothing more. -/
def next (cfg : Cfg) (s : State) (e : Event) : State :=
  if s.ended then s else stepLive cfg s e

inductive Reachable (cfg : Cfg) : State → Prop
  | init : Reachable cfg (init cfg)
  | step {s : State} (e : Event) : Reachable cfg s → Reachable cfg (next cfg s e)

def run (cfg : Cfg) (s : State) : List Event → State
  | [] => s
  | e :: es => run cfg (next cfg s e) es

theorem run_reachable {cfg : Cfg} {s : State} (h : Reachable cfg s) :
    ∀ es, Reachable cfg (run cfg s es) := by
  intro es
  induction es generalizing s with
  | nil => exact h
  | cons e es ih => exact ih (Reachable.step e h)

/-! ## The invariant -/

/-- What the code keeps, all at once. -/
structure Inv (s : State) : Prop where
  state_waits : s.stateOut = true → s.ok = true ∨ (s.peer = some true ∧ s.asked = false)
  rom_waits : s.romOut = true → s.ok = true ∧ s.peer = some false
  held_waits : s.held = true → s.ok = true
  boots_waits : s.inited = true → s.peer = some true ∨ (s.ok = true ∧ s.romDone = true)
  ok_asked : s.ok = true → s.asked = true
  asked_peer : s.asked = true → s.peer = some false
  rom_in : s.romIn = true → s.asked = true
  done_in : s.romDone = true → s.romIn = true
  inited_peer : s.inited = true → s.peer.isSome = true
  inited_asked : s.inited = true → s.asked = true → s.ok = true ∧ s.romDone = true
  peer_asked : s.peer = some false → s.asked = true

theorem inv_init : Inv (init code) := by
  constructor <;> simp [init, code]

theorem inv_sendState {s : State} (h : Inv s)
    (hw : s.ok = true ∨ (s.peer = some true ∧ s.asked = false)) : Inv (sendState s) := by
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
  exact ⟨fun _ => hw, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩

theorem inv_sendRom {s : State} (h : Inv s) (hw : s.ok = true) : Inv (sendRom s) := by
  unfold sendRom
  split
  · exact h
  · obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
    exact ⟨h1, fun _ => ⟨hw, h6 (h5 hw)⟩, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩

theorem inv_hold {s : State} (h : Inv s) : Inv (hold s) := by
  unfold hold
  split
  · rename_i hc
    obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
    simp only [Bool.and_eq_true, Bool.not_eq_true'] at hc
    exact ⟨h1, h2, fun _ => hc.1.1.1, h4, h5, h6, h7, h8, h9, h10, h11⟩
  · exact h

theorem inv_tryInit {s : State} (h : Inv s) : Inv (tryInit s) := by
  unfold tryInit
  split
  · rename_i hc
    obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
    simp only [Bool.and_eq_true, Bool.not_eq_true', Bool.or_eq_true] at hc
    obtain ⟨⟨⟨_, hp⟩, _⟩, hx⟩ := hc
    refine ⟨h1, h2, h3, ?_, h5, h6, h7, h8, fun _ => hp, ?_, h11⟩
    · intro _
      cases hx with
      | inl ha =>
        left
        cases hq : s.peer with
        | none => simp [hq] at hp
        | some b =>
          cases b
          · have := h11 hq; simp_all
          · rfl
      | inr hr => exact Or.inr ⟨hr.2, hr.1⟩
    · intro _ ha
      cases hx with
      | inl hn => simp_all
      | inr hr => exact ⟨hr.2, hr.1⟩
  · exact h

theorem inv_onHello {s : State} (h : Inv s) (same named : Bool) :
    Inv (onHello code same named s) := by
  obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
  unfold onHello
  cases hp : s.peer with
  | some b => simp only [code, Option.isSome_some, Bool.and_self, ite_true]; exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
  | none =>
    -- No HELLO yet: nothing asked, sent, taken or built.
    have ha : s.asked = false := by
      cases hq : s.asked
      · rfl
      · simp [h6 hq] at hp
    have hk : s.ok = false := by
      cases hq : s.ok
      · rfl
      · simp [h5 hq] at ha
    have hso : s.stateOut = false := by
      cases hq : s.stateOut
      · rfl
      · rcases h1 hq with h | h <;> simp_all
    have hro : s.romOut = false := by
      cases hq : s.romOut
      · rfl
      · simp_all
    have hri : s.romIn = false := by
      cases hq : s.romIn
      · rfl
      · simp_all
    have hrd : s.romDone = false := by
      cases hq : s.romDone
      · rfl
      · simp_all
    have hhe : s.held = false := by
      cases hq : s.held
      · rfl
      · simp_all
    have hin : s.inited = false := by
      cases hq : s.inited
      · rfl
      · simp_all
    cases same <;> constructor <;>
      simp [code, sendState, ha, hk, hso, hro, hri, hrd, hhe, hin]

theorem ok_sendRom {s : State} (h : s.ok = true) : (sendRom s).ok = true := by
  unfold sendRom; split <;> exact h

theorem ok_answerRom {s : State} (h : s.ok = true) : (answerRom s).ok = true := by
  unfold answerRom; split
  · exact h
  · exact ok_sendRom h

theorem inv_answerRom {s : State} (h : Inv s) (hk : s.ok = true) : Inv (answerRom s) := by
  unfold answerRom; split
  · exact h
  · exact inv_sendRom h hk

theorem inv_sendWanted {s : State} (h : Inv s) (hk : s.ok = true) : Inv (sendWanted s) := by
  unfold sendWanted; split
  · exact inv_sendRom h hk
  · exact h

theorem inv_onYes {s : State} (h : Inv s) : Inv (onYes s) := by
  unfold onYes
  split
  · exact h
  · rename_i hc
    simp only [Bool.or_eq_true, Bool.not_eq_true', not_or, Bool.not_eq_false] at hc
    obtain ⟨hq, hk⟩ := hc
    have h0 : Inv { s with ok := true } := by
      obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
      refine ⟨fun x => Or.inl rfl, fun x => ⟨rfl, (h2 x).2⟩, fun _ => rfl, ?_, fun _ => hq,
        h6, h7, h8, h9, ?_, h11⟩
      · intro hi; rcases h4 hi with hp | ⟨_, hd⟩
        · exact Or.inl hp
        · exact Or.inr ⟨rfl, hd⟩
      · intro hi ha; exact ⟨rfl, (h10 hi ha).2⟩
    have h1 := inv_hold (inv_sendState h0 (Or.inl rfl))
    have hok : (hold (sendState { s with ok := true })).ok = true := by
      unfold hold sendState; split <;> rfl
    exact inv_tryInit (inv_sendWanted (inv_answerRom h1 hok) (ok_answerRom hok))

theorem inv_next {s : State} (h : Inv s) (e : Event) : Inv (next code s e) := by
  unfold next
  split
  · exact h
  · cases e with
    | hello same named => exact inv_tryInit (inv_onHello h same named)
    | state =>
      apply inv_tryInit
      obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
      exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
    | romBegin =>
      simp only [stepLive, code, Bool.true_and]
      by_cases hc : (!s.asked || s.romIn) = true
      · simp only [hc, ite_true]; exact h
      · simp only [hc, Bool.false_eq_true, ite_false]
        simp only [Bool.or_eq_true, Bool.not_eq_true', not_or, Bool.not_eq_false] at hc
        obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
        exact ⟨h1, h2, h3, h4, h5, h6, fun _ => hc.1, fun _ => rfl, h9, h10, h11⟩
    | romEnd =>
      simp only [stepLive]
      split
      · rename_i hc
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at hc
        apply inv_tryInit; apply inv_hold
        obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
        refine ⟨h1, h2, h3, ?_, h5, h6, h7, fun _ => hc.1, h9, ?_, h11⟩
        · intro hi; rcases h4 hi with hp | ⟨ho, _⟩
          · exact Or.inl hp
          · exact Or.inr ⟨ho, rfl⟩
        · intro hi ha; exact ⟨(h10 hi ha).1, rfl⟩
      · exact h
    | needRom =>
      simp only [stepLive]
      split
      · rename_i hk; exact inv_sendRom h hk
      · obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
        exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
    | haveRom =>
      obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
      exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
    | yes => exact inv_onYes h
    | no =>
      simp only [stepLive]
      split
      · exact h
      · obtain ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩ := h
        exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩

theorem inv_reachable {s : State} (h : Reachable code s) : Inv s := by
  induction h with
  | init => exact inv_init
  | step e _ ih => exact inv_next ih e

/-! ## The properties -/

/-- The player's state goes only to a friend whose HELLO named this very game
(and who was never asked about), or after the player's yes. -/
theorem state_waits {s : State} (h : Reachable code s) (hs : s.stateOut = true) :
    s.ok = true ∨ (s.peer = some true ∧ s.asked = false) :=
  (inv_reachable h).state_waits hs

/-- The player's game goes only after the yes, and only to a friend on another game. -/
theorem rom_waits {s : State} (h : Reachable code s) (hs : s.romOut = true) :
    s.ok = true ∧ s.peer = some false :=
  (inv_reachable h).rom_waits hs

/-- The friend's game is kept for next time only after the yes. -/
theorem held_waits {s : State} (h : Reachable code s) (hs : s.held = true) : s.ok = true :=
  (inv_reachable h).held_waits hs

/-- The session boots the friend's other game only after the yes, with it whole. -/
theorem boots_waits {s : State} (h : Reachable code s) (hs : s.inited = true) :
    s.peer = some true ∨ (s.ok = true ∧ s.romDone = true) :=
  (inv_reachable h).boots_waits hs

/-- A ROM is taken only from a friend whose game differs. -/
theorem rom_in_waits {s : State} (h : Reachable code s) (hs : s.romIn = true) :
    s.peer = some false :=
  (inv_reachable h).asked_peer ((inv_reachable h).rom_in hs)

/-- Once the friend's HELLO has said whose game it is, nothing it sends changes that. -/
theorem verdict_fixed {s : State} (_h : Reachable code s) {b : Bool} (hp : s.peer = some b)
    (e : Event) : (next code s e).peer = some b := by
  have ht : ∀ t : State, t.peer = some b → (tryInit t).peer = some b := by
    intro t ht; unfold tryInit; split <;> exact ht
  have hh : ∀ t : State, t.peer = some b → (hold t).peer = some b := by
    intro t ht; unfold hold; split <;> exact ht
  have hr : ∀ t : State, t.peer = some b → (sendRom t).peer = some b := by
    intro t ht; unfold sendRom; split <;> exact ht
  unfold next
  split
  · exact hp
  · cases e with
    | hello same named =>
      apply ht; unfold onHello; simp [code, hp]
    | state => exact ht _ hp
    | romBegin => simp only [stepLive]; split <;> exact hp
    | romEnd => simp only [stepLive]; split
                · exact ht _ (hh _ hp)
                · exact hp
    | needRom => simp only [stepLive]; split
                 · exact hr _ hp
                 · exact hp
    | haveRom => exact hp
    | yes =>
      simp only [stepLive]; unfold onYes; split
      · exact hp
      · apply ht
        have h1 : (hold (sendState { s with ok := true })).peer = some b := hh _ hp
        have h2 : (answerRom (hold (sendState { s with ok := true }))).peer = some b := by
          unfold answerRom; split
          · exact h1
          · exact hr _ h1
        unfold sendWanted; split
        · exact hr _ h2
        · exact h2
    | no => simp only [stepLive]; split <;> exact hp

/-! ## Both kinds of pair still link -/

/-- Same game: the HELLO, the friend's state, and the session boots; ours went. -/
theorem links_same :
    let s := run code (init code) [.hello true true, .state]
    s.inited = true ∧ s.stateOut = true ∧ s.romOut = false := by decide

/-- Different games: the question, the yes, the friend's game and state; it is
kept, ours went when asked for, and the session boots. -/
theorem links_different :
    let s := run code (init code) [.hello false true, .yes, .needRom, .romBegin, .romEnd, .state]
    s.inited = true ∧ s.held = true ∧ s.stateOut = true ∧ s.romOut = true := by decide

/-- An older friend (no whole-ROM identity) is sent our game on the yes. -/
theorem links_older :
    let s := run code (init code) [.hello false false, .yes, .romBegin, .romEnd, .state]
    s.inited = true ∧ s.held = false ∧ s.romOut = true := by decide

/-! ## What the gates close -/

/-- Before: a stranger on the code with another game gets the player's state,
though the player says no. -/
theorem bug_state_before_yes :
    let s := run before (init before) [.hello false true, .no]
    s.ended = true ∧ s.ok = false ∧ s.stateOut = true := by decide

/-- ...and the code sends it nothing. -/
theorem regress_state_before_yes :
    let s := run code (init code) [.hello false true, .no]
    s.ended = true ∧ s.stateOut = false ∧ s.romOut = false := by decide

/-- Without the one-HELLO gate, a second HELLO claiming our game, after the
question, releases the state with no yes. -/
theorem bug_second_hello_sends_state :
    let s := run noGate (init noGate) [.hello false true, .hello true true]
    s.asked = true ∧ s.ok = false ∧ s.stateOut = true := by decide

theorem regress_second_hello :
    let s := run code (init code) [.hello false true, .hello true true]
    s.asked = true ∧ s.stateOut = false := by decide

end WebState.LinkConsent

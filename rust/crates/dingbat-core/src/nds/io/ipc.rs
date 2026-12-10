//! Port of src/dingbat/nds/io/ipc.nim.
//!
//! PORT: IpcEnd's `irq` cursors are parameters: every proc that raises an
//! IRQ takes `irq9, irq7` (n.irq9 / n.irq7) after `p`. `sides` split-borrows
//! the two ends from `p.q`; `sides_irq` picks the matching controllers.

use crate::nds::*;

pub fn new_ipc() -> Ipc {
    // PORT: Nim wires `IpcEnd(irq: irq9)` / `IpcEnd(irq: irq7)`; cursors dropped.
    Ipc {
        arm9: IpcEnd::default(),
        arm7: IpcEnd::default(),
        q: [VecDeque::with_capacity(16), VecDeque::with_capacity(16)],
    }
}

impl IpcEnd {
    /// (me, other).
    pub fn sides<'a>(&'a mut self, arm7: &'a mut IpcEnd, is9: bool) -> (&'a mut IpcEnd, &'a mut IpcEnd) {
        if is9 { (self, arm7) } else { (arm7, self) }
    }
}

impl IrqCtl {
    /// (me.irq, other.irq).
    pub fn sides_irq<'a>(&'a mut self, irq7: &'a mut IrqCtl, is9: bool) -> (&'a mut IrqCtl, &'a mut IrqCtl) {
        if is9 { (self, irq7) } else { (irq7, self) }
    }
}

impl Ipc {
    /// Read-only `sides`.
    pub fn sides_ref(&self, is9: bool) -> (&IpcEnd, &IpcEnd) {
        if is9 { (&self.arm9, &self.arm7) } else { (&self.arm7, &self.arm9) }
    }
}

#[inline(always)]
pub fn send_q(q: &mut [VecDeque<u32>; 2], is9: bool) -> &mut VecDeque<u32> {
    &mut q[if is9 { 0 } else { 1 }]
}

#[inline(always)]
pub fn recv_q(q: &mut [VecDeque<u32>; 2], is9: bool) -> &mut VecDeque<u32> {
    &mut q[if is9 { 1 } else { 0 }]
}

impl Ipc {
    pub fn read_sync(&self, is9: bool) -> u32 {
        let (me, other) = self.sides_ref(is9);
        ((other.sync_out & 0xF) as u32) | ((me.sync_out as u32) << 8) | (if me.sync_irq_enable { 0x4000u32 } else { 0 })
    }

    pub fn write_sync(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, is9: bool, v: u32, mask: u32) {
        let (me, other) = self.arm9.sides(&mut self.arm7, is9);
        let (_me_irq, other_irq) = irq9.sides_irq(irq7, is9);
        if (mask & 0xFF00) != 0 {
            me.sync_out = ((v >> 8) & 0xF) as u8;
            me.sync_irq_enable = (v & 0x4000) != 0;
            if (v & 0x2000) != 0 && other.sync_irq_enable {
                other_irq.raise_irq(irqIpcSync);
            }
        }
    }

    pub fn read_fifocnt(&self, is9: bool) -> u32 {
        let (me, _) = self.sides_ref(is9);
        let s = self.q[if is9 { 0 } else { 1 }].len();
        let r = self.q[if is9 { 1 } else { 0 }].len();
        (if s == 0 { 1u32 } else { 0 })
            | (if s >= 16 { 2u32 } else { 0 })
            | (if me.send_empty_irq { 4u32 } else { 0 })
            | (if r == 0 { 0x100u32 } else { 0 })
            | (if r >= 16 { 0x200u32 } else { 0 })
            | (if me.recv_irq { 0x400u32 } else { 0 })
            | (if me.error { 0x4000u32 } else { 0 })
            | (if me.fifo_enable { 0x8000u32 } else { 0 })
    }

    pub fn write_fifocnt(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, is9: bool, v: u32, mask: u32) {
        let Ipc { arm9, arm7, q } = self;
        let (me, _) = arm9.sides(arm7, is9);
        let (me_irq, _) = irq9.sides_irq(irq7, is9);
        if (mask & 0xFF) != 0 {
            let was = me.send_empty_irq;
            me.send_empty_irq = (v & 4) != 0;
            let had = send_q(q, is9).len() > 0;
            if (v & 8) != 0 {
                send_q(q, is9).clear();
            }
            // IF.17 rises on the 0->1 edge of (enable and send-empty): enabling it
            // over an empty FIFO, or clearing a non-empty FIFO while enabled
            let empty = send_q(q, is9).len() == 0;
            if me.send_empty_irq && empty && (!was || had) {
                me_irq.raise_irq(irqIpcSendEmpty);
            }
        }
        if (mask & 0xFF00) != 0 {
            let was = me.recv_irq;
            me.recv_irq = (v & 0x400) != 0;
            if (v & 0x4000) != 0 {
                me.error = false;
            }
            me.fifo_enable = (v & 0x8000) != 0;
            if me.recv_irq && !was && recv_q(q, is9).len() > 0 {
                me_irq.raise_irq(irqIpcRecvNotEmpty);
            }
        }
    }

    pub fn send(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, is9: bool, v: u32) {
        let Ipc { arm9, arm7, q } = self;
        let (me, other) = arm9.sides(arm7, is9);
        let (_me_irq, other_irq) = irq9.sides_irq(irq7, is9);
        if !me.fifo_enable {
            return;
        }
        let q = send_q(q, is9);
        if q.len() >= 16 {
            me.error = true;
            return;
        }
        let was_empty = q.len() == 0;
        q.push_back(v);
        if was_empty && other.recv_irq {
            other_irq.raise_irq(irqIpcRecvNotEmpty);
        }
    }

    pub fn recv(&mut self, irq9: &mut IrqCtl, irq7: &mut IrqCtl, is9: bool) -> u32 {
        let Ipc { arm9, arm7, q } = self;
        let (me, other) = arm9.sides(arm7, is9);
        let (_me_irq, other_irq) = irq9.sides_irq(irq7, is9);
        let q = recv_q(q, is9);
        if !me.fifo_enable {
            return if q.len() > 0 { *q.front().unwrap() } else { me.last_recv };
        }
        if q.len() == 0 {
            me.error = true;
            return me.last_recv;
        }
        me.last_recv = q.pop_front().unwrap();
        if q.len() == 0 && other.send_empty_irq {
            other_irq.raise_irq(irqIpcSendEmpty);
        }
        me.last_recv
    }
}

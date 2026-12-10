//! methodize <def-crate-src> <other-src-dir>... [--dry] [--keep=Type,..]
//!
//! Phase 1 (definitions, in the first directory): every module-level
//! `fn f(x: &T, ..)` / `fn f(x: &mut T, ..)` where T is a struct or enum of
//! that crate becomes `impl T { fn f(&self, ..) }`.
//! Phase 2 (calls, in every directory): `f(recv, args)` becomes
//! `recv.f(args)`. Uses of a converted function as a value are left for the
//! compiler to point out.
use proc_macro2::{Delimiter, LineColumn, Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use syn::visit::Visit;

struct Src {
    text: String,
    line_starts: Vec<usize>,
}
impl Src {
    fn new(text: String) -> Src {
        let mut line_starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Src { text, line_starts }
    }
    fn off(&self, lc: LineColumn) -> usize {
        let ls = self.line_starts[lc.line - 1];
        self.text[ls..].char_indices().nth(lc.column).map(|(i, _)| ls + i).unwrap_or(self.text.len())
    }
    fn range(&self, t: &TokenTree) -> (usize, usize) {
        let s = t.span();
        (self.off(s.start()), self.off(s.end()))
    }
}

#[derive(Clone, Debug)]
struct FnInfo {
    file: PathBuf,
    module: Vec<String>,
    name: String,
    new_name: String,
    recv: String,
    nparams: usize,
    /// A method of this name exists already: the function stays as it is.
    keep_free: bool,
}

struct Def {
    info_idx: usize,
    arg: (usize, usize),
    name: (usize, usize),
    self_text: String,
    pname: Option<String>,
    body: (usize, usize),
    item: (usize, usize),
    parent: usize,
}

struct Edit {
    start: usize,
    end: usize,
    text: String,
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(p);
        }
    }
}

fn module_of(root: &Path, file: &Path) -> Vec<String> {
    let rel = file.strip_prefix(root).unwrap();
    let mut m: Vec<String> = rel.iter().map(|s| s.to_string_lossy().to_string()).collect();
    let last = m.pop().unwrap();
    let stem = last.trim_end_matches(".rs");
    if stem != "mod" && stem != "lib" && stem != "main" {
        m.push(stem.to_string());
    }
    m
}

fn flat(ts: TokenStream, out: &mut Vec<TokenTree>) {
    for t in ts {
        if let TokenTree::Group(g) = &t {
            flat(g.stream(), out);
        }
        out.push(t);
    }
}

fn is_punct(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}
fn ident_of(t: &TokenTree) -> Option<String> {
    if let TokenTree::Ident(i) = t { Some(i.to_string()) } else { None }
}

struct Shadow<'a> {
    name: &'a str,
    hit: bool,
}
impl<'a, 'ast> Visit<'ast> for Shadow<'a> {
    fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
        if p.ident == self.name {
            self.hit = true;
        }
        syn::visit::visit_pat_ident(self, p);
    }
}

struct Collector<'a> {
    src: &'a Src,
    file: &'a Path,
    module: Vec<String>,
    types: &'a HashSet<String>,
    keep: &'a HashSet<String>,
    infos: &'a mut Vec<FnInfo>,
    defs: Vec<Def>,
    existing: &'a mut HashSet<(String, String)>,
    skipped: &'a mut Vec<String>,
    parent: usize,
    next_parent: usize,
}

impl<'a> Collector<'a> {
    fn items(&mut self, items: &[syn::Item]) {
        for it in items {
            match it {
                syn::Item::Mod(m) => {
                    if let Some((_, inner)) = &m.content {
                        self.module.push(m.ident.to_string());
                        let saved = self.parent;
                        self.next_parent += 1;
                        self.parent = self.next_parent;
                        self.items(inner);
                        self.parent = saved;
                        self.module.pop();
                    }
                }
                syn::Item::Impl(im) => {
                    if let syn::Type::Path(tp) = &*im.self_ty {
                        if let Some(seg) = tp.path.segments.last() {
                            for ii in &im.items {
                                if let syn::ImplItem::Fn(f) = ii {
                                    self.existing.insert((seg.ident.to_string(), f.sig.ident.to_string()));
                                }
                            }
                        }
                    }
                }
                syn::Item::Fn(f) => self.func(f),
                _ => {}
            }
        }
    }

    fn func(&mut self, f: &syn::ItemFn) {
        let name = f.sig.ident.to_string();
        if f.sig.abi.is_some() {
            return;
        }
        for a in &f.attrs {
            let p = a.path().to_token_stream().to_string();
            if p == "no_mangle" || p == "test" || p == "export_name" || p.contains("unsafe") {
                return;
            }
        }
        let Some(syn::FnArg::Typed(pt)) = f.sig.inputs.first() else { return };
        let pname = match &*pt.pat {
            syn::Pat::Ident(pi) if pi.by_ref.is_none() && pi.subpat.is_none() && pi.mutability.is_none() => {
                Some(pi.ident.to_string())
            }
            syn::Pat::Wild(_) => None,
            _ => return,
        };
        let syn::Type::Reference(r) = &*pt.ty else { return };
        let syn::Type::Path(tp) = &*r.elem else { return };
        if tp.qself.is_some() || tp.path.segments.len() != 1 {
            return;
        }
        let seg = &tp.path.segments[0];
        if !matches!(seg.arguments, syn::PathArguments::None) {
            return;
        }
        let recv = seg.ident.to_string();
        if !self.types.contains(&recv) || self.keep.contains(&recv) {
            return;
        }
        for g in f.sig.generics.type_params() {
            if g.ident == recv {
                return;
            }
        }
        if let Some(pn) = &pname {
            let mut sh = Shadow { name: pn, hit: false };
            sh.visit_block(&f.block);
            if sh.hit {
                self.skipped.push(format!("{}: {} (parameter {} is rebound in the body)", self.file.display(), name, pn));
                return;
            }
        }
        let mut self_text = String::from("&");
        if let Some(lt) = &r.lifetime {
            self_text += &format!("{} ", lt.to_token_stream());
        }
        if r.mutability.is_some() {
            self_text += "mut ";
        }
        self_text += "self";
        let mut toks = Vec::new();
        flat(pt.to_token_stream(), &mut toks);
        let arg = toks.iter().map(|t| self.src.range(t)).fold((usize::MAX, 0), |a, r| (a.0.min(r.0), a.1.max(r.1)));
        let mut toks = Vec::new();
        flat(f.to_token_stream(), &mut toks);
        let mut item =
            toks.iter().map(|t| self.src.range(t)).fold((usize::MAX, 0), |a, r| (a.0.min(r.0), a.1.max(r.1)));
        // Take the plain comment lines directly above along.
        loop {
            let line_start = self.src.text[..item.0].rfind('\n').map(|i| i + 1).unwrap_or(0);
            if self.src.text[line_start..item.0].trim() != "" || line_start == 0 {
                item.0 = if self.src.text[line_start..item.0].trim() == "" { line_start } else { item.0 };
                break;
            }
            let prev_start = self.src.text[..line_start - 1].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let prev = self.src.text[prev_start..line_start].trim();
            if prev.starts_with("//") && !prev.starts_with("//!") {
                item.0 = prev_start;
            } else {
                item.0 = line_start;
                break;
            }
        }
        let mut btoks = Vec::new();
        flat(f.block.to_token_stream(), &mut btoks);
        let body =
            btoks.iter().map(|t| self.src.range(t)).fold((usize::MAX, 0), |a, r| (a.0.min(r.0), a.1.max(r.1)));
        self.infos.push(FnInfo {
            file: self.file.to_path_buf(),
            module: self.module.clone(),
            name: name.clone(),
            new_name: name,
            recv,
            nparams: f.sig.inputs.len(),
            keep_free: false,
        });
        let name_tok = TokenTree::Ident(f.sig.ident.clone());
        self.defs.push(Def {
            info_idx: self.infos.len() - 1,
            arg,
            name: self.src.range(&name_tok),
            self_text,
            pname,
            body,
            item,
            parent: self.parent,
        });
    }
}

fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = String::with_capacity(text.len() + 1024);
    let mut pos = 0;
    for e in edits {
        assert!(e.start >= pos, "overlapping edits at {}", e.start);
        out.push_str(&text[pos..e.start]);
        out.push_str(&e.text);
        pos = e.end;
    }
    out.push_str(&text[pos..]);
    out
}

const KEYWORDS: &[&str] = &[
    "if", "match", "loop", "while", "for", "unsafe", "move", "return", "break", "continue", "let", "as", "in", "mut",
    "ref", "dyn", "impl", "fn", "const", "static", "else", "async",
];

/// `atom (.ident | .lit | ::ident | ::<..> | (..) | [..] | ?)*`
fn simple_receiver(r: &[TokenTree]) -> bool {
    let mut i;
    match r.first() {
        Some(TokenTree::Ident(id)) if !KEYWORDS.contains(&id.to_string().as_str()) => i = 1,
        Some(TokenTree::Punct(p)) if p.as_char() == '$' && matches!(r.get(1), Some(TokenTree::Ident(_))) => i = 2,
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => i = 1,
        _ => return false,
    }
    while i < r.len() {
        match &r[i] {
            TokenTree::Punct(p) if p.as_char() == '.' => match r.get(i + 1) {
                Some(TokenTree::Ident(_)) | Some(TokenTree::Literal(_)) => i += 2,
                _ => return false,
            },
            TokenTree::Punct(p) if p.as_char() == ':' => {
                if !(i + 2 < r.len() && is_punct(&r[i + 1], ':')) {
                    return false;
                }
                if matches!(r[i + 2], TokenTree::Ident(_)) {
                    i += 3;
                } else if is_punct(&r[i + 2], '<') {
                    let Some(m) = close_angle(r, i + 2) else { return false };
                    i = m + 1;
                } else {
                    return false;
                }
            }
            TokenTree::Punct(p) if p.as_char() == '?' => i += 1,
            TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis || g.delimiter() == Delimiter::Bracket => {
                i += 1
            }
            _ => return false,
        }
    }
    true
}

/// Index of the `>` closing the `<` at `open`.
fn close_angle(t: &[TokenTree], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut m = open;
    while m < t.len() {
        if is_punct(&t[m], '<') {
            depth += 1;
        } else if is_punct(&t[m], '>') {
            let arrow = m > 0 && matches!(&t[m - 1], TokenTree::Punct(p) if p.as_char() == '-' && p.spacing() == Spacing::Joint);
            if !arrow {
                depth -= 1;
                if depth == 0 {
                    return Some(m);
                }
            }
        } else if is_punct(&t[m], ';') {
            return None;
        }
        m += 1;
    }
    None
}

struct CallCtx<'a> {
    src: &'a Src,
    file: &'a Path,
    in_def_crate: bool,
    core_dir: Option<String>,
    by_name: &'a HashMap<String, Vec<usize>>,
    infos: &'a [FnInfo],
    local_fns: &'a HashSet<String>,
    crate_fns: &'a HashSet<String>,
    def_free: &'a HashMap<String, HashSet<String>>,
    edits: Vec<Edit>,
    report: &'a mut Vec<String>,
}

impl<'a> CallCtx<'a> {
    fn scan(&mut self, ts: TokenStream) {
        let t: Vec<TokenTree> = ts.into_iter().collect();
        for i in 0..t.len() {
            if let TokenTree::Group(g) = &t[i] {
                self.scan(g.stream());
            }
            let Some(name) = ident_of(&t[i]) else { continue };
            let Some(cands) = self.by_name.get(&name) else { continue };
            if i > 0 {
                if ident_of(&t[i - 1]).as_deref() == Some("fn") {
                    continue;
                }
                if is_punct(&t[i - 1], '.') || is_punct(&t[i - 1], '$') {
                    continue;
                }
            }
            // Path prefix.
            let mut j = i;
            let mut prefix: Vec<String> = Vec::new();
            while j >= 3 && is_punct(&t[j - 1], ':') && is_punct(&t[j - 2], ':') {
                if let Some(seg) = ident_of(&t[j - 3]) {
                    prefix.insert(0, seg);
                    j -= 3;
                } else {
                    break;
                }
            }
            if j >= 2 && is_punct(&t[j - 1], ':') && is_punct(&t[j - 2], ':') {
                continue; // `<T>::f`, `X::<Y>::f`, `::f`
            }
            if j > 0 && (is_punct(&t[j - 1], '.') || is_punct(&t[j - 1], '$')) {
                continue;
            }
            // Turbofish.
            let mut k = i + 1;
            let mut turbo = String::new();
            if k + 2 < t.len() && is_punct(&t[k], ':') && is_punct(&t[k + 1], ':') && is_punct(&t[k + 2], '<') {
                let Some(m) = close_angle(&t, k + 2) else { continue };
                turbo = self.src.text[self.src.range(&t[k]).0..self.src.range(&t[m]).1].to_string();
                k = m + 1;
            }
            let Some(TokenTree::Group(g)) = t.get(k) else { continue };
            if g.delimiter() != Delimiter::Parenthesis {
                continue;
            }
            let args: Vec<TokenTree> = g.stream().into_iter().collect();
            if args.is_empty() {
                continue;
            }
            // First argument and argument count.
            let (a0_len, nargs) = split_args(&args, g.stream());
            let a0 = &args[..a0_len];
            if a0.is_empty() {
                continue;
            }
            // Which definition?
            let q: Vec<&String> =
                prefix.iter().filter(|s| !matches!(s.as_str(), "crate" | "super" | "self" | "dingbat_core")).collect();
            let mut pick: Vec<usize> = cands.iter().copied().filter(|&c| self.infos[c].nparams == nargs).collect();
            if pick.is_empty() {
                continue;
            }
            if !q.is_empty() {
                let ends: Vec<usize> = pick
                    .iter()
                    .copied()
                    .filter(|&c| {
                        let m = &self.infos[c].module;
                        m.len() >= q.len() && m[m.len() - q.len()..].iter().zip(&q).all(|(a, b)| a == *b)
                    })
                    .collect();
                if !ends.is_empty() {
                    pick = ends;
                } else {
                    let within: Vec<usize> = pick
                        .iter()
                        .copied()
                        .filter(|&c| {
                            let m = &self.infos[c].module;
                            m.windows(q.len()).any(|w| w.iter().zip(&q).all(|(a, b)| a == *b))
                        })
                        .collect();
                    if within.is_empty() {
                        continue;
                    }
                    pick = within;
                }
            } else {
                if self.local_fns.contains(&name) {
                    continue;
                }
                let same_file: Vec<usize> = pick.iter().copied().filter(|&c| self.infos[c].file == self.file).collect();
                if !same_file.is_empty() {
                    pick = same_file;
                } else if !self.in_def_crate && self.crate_fns.contains(&name) {
                    self.report.push(format!("{}: {}() left alone, the crate has its own", self.file.display(), name));
                    continue;
                } else if self.def_free.get(&name).is_some_and(|dirs| match &self.core_dir {
                    Some(cd) => dirs.contains(cd),
                    None => true,
                }) {
                    let line = t[i].span().start().line;
                    self.report.push(format!(
                        "{}:{}: {}() left alone, a free function of that name remains",
                        self.file.display(),
                        line,
                        name
                    ));
                    continue;
                } else if let Some(cd) = &self.core_dir {
                    let same_core: Vec<usize> =
                        pick.iter().copied().filter(|&c| self.infos[c].module.first() == Some(cd)).collect();
                    if !same_core.is_empty() {
                        pick = same_core;
                    }
                }
            }
            let new_name = self.infos[pick[0]].new_name.clone();
            if pick.iter().any(|&c| self.infos[c].new_name != new_name) {
                let line = t[i].span().start().line;
                self.report.push(format!("{}:{}: {}() ambiguous, left alone", self.file.display(), line, name));
                continue;
            }
            // Receiver text.
            let mut s = 0;
            if is_punct(&a0[s], '&') {
                s += 1;
                if s < a0.len() && ident_of(&a0[s]).as_deref() == Some("mut") {
                    s += 1;
                }
            }
            while s < a0.len() && is_punct(&a0[s], '*') {
                s += 1;
            }
            if s >= a0.len() {
                continue;
            }
            let a0_start = self.src.range(&a0[0]).0;
            let a0_end = self.src.range(&a0[a0.len() - 1]).1;
            let recv = if simple_receiver(&a0[s..]) {
                self.src.text[self.src.range(&a0[s]).0..a0_end].to_string()
            } else {
                format!("({})", &self.src.text[a0_start..a0_end])
            };
            let start = self.src.range(&t[j]).0;
            let mut end = a0_end;
            if a0_len < args.len() {
                end = self.src.range(&args[a0_len]).1; // the comma
                let rest = &self.src.text[end..];
                end += rest.len() - rest.trim_start().len();
            }
            self.edits.push(Edit { start, end, text: format!("{recv}.{new_name}{turbo}(") });
        }
    }
}

/// (tokens in the first argument, number of arguments)
fn split_args(args: &[TokenTree], stream: TokenStream) -> (usize, usize) {
    use syn::parse::Parser;
    type Args = syn::punctuated::Punctuated<syn::Expr, syn::Token![,]>;
    if let Ok(p) = Args::parse_terminated.parse2(stream) {
        let n = p.len();
        let first = p.first().unwrap().to_token_stream().into_iter().count();
        return (first, n);
    }
    // Macro bodies (`$x`) and the like: split on commas outside angle brackets.
    let mut depth = 0i32;
    let mut first = None;
    let mut n = 1;
    for (i, t) in args.iter().enumerate() {
        if is_punct(t, '<') {
            depth += 1;
        } else if is_punct(t, '>') {
            depth -= 1;
        } else if is_punct(t, ',') && depth <= 0 {
            if first.is_none() {
                first = Some(i);
            }
            if i + 1 < args.len() {
                n += 1;
            }
        }
    }
    (first.unwrap_or(args.len()), n)
}

fn param_names(ts: TokenStream, names: &HashMap<String, Vec<usize>>, out: &mut HashSet<String>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for i in 0..t.len() {
        if let TokenTree::Group(g) = &t[i] {
            param_names(g.stream(), names, out);
        }
        if ident_of(&t[i]).as_deref() != Some("fn") {
            continue;
        }
        for k in i + 1..t.len().min(i + 40) {
            if let TokenTree::Group(g) = &t[k] {
                if g.delimiter() == Delimiter::Parenthesis {
                    let a: Vec<TokenTree> = g.stream().into_iter().collect();
                    for (x, tok) in a.iter().enumerate() {
                        if let Some(n) = ident_of(tok) {
                            let colon = a.get(x + 1).is_some_and(|c| is_punct(c, ':'))
                                && !a.get(x + 2).is_some_and(|c| is_punct(c, ':'));
                            if colon && names.contains_key(&n) {
                                out.insert(n);
                            }
                        }
                    }
                }
                break;
            }
        }
    }
}

fn only_comments(s: &str) -> bool {
    s.lines().all(|l| l.trim().is_empty() || (l.trim().starts_with("//") && !l.trim().starts_with("//!")))
}

fn fn_names(ts: TokenStream, depth0_only: bool, out: &mut HashSet<String>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for i in 0..t.len() {
        if let TokenTree::Group(g) = &t[i] {
            if !depth0_only {
                fn_names(g.stream(), false, out);
            }
        }
        if ident_of(&t[i]).as_deref() == Some("fn") {
            if let Some(n) = t.get(i + 1).and_then(ident_of) {
                out.insert(n);
            }
        }
    }
}

fn main() {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut dry = false;
    // --keep=T,U: functions on these types stay free (callbacks over a
    // lifetime-generic type cannot be methods and still be `fn` pointers).
    let mut keep: HashSet<String> = HashSet::new();
    for a in std::env::args().skip(1) {
        if a == "--dry" {
            dry = true;
        } else if let Some(k) = a.strip_prefix("--keep=") {
            keep.extend(k.split(',').map(|s| s.to_string()));
        } else {
            dirs.push(PathBuf::from(a));
        }
    }
    let def_root = dirs[0].clone();
    let mut def_files = Vec::new();
    rs_files(&def_root, &mut def_files);

    // Types of the defining crate.
    let mut types = HashSet::new();
    let mut lifetime_types = HashSet::new();
    for f in &def_files {
        let text = std::fs::read_to_string(f).unwrap();
        let mut toks = Vec::new();
        flat(text.parse::<TokenStream>().unwrap(), &mut toks);
        let mut leaves: Vec<TokenTree> = toks.into_iter().filter(|t| !matches!(t, TokenTree::Group(_))).collect();
        let src = Src::new(text.clone());
        leaves.sort_by_key(|t| src.range(t).0);
        for (i, w) in leaves.windows(2).enumerate() {
            if matches!(ident_of(&w[0]).as_deref(), Some("struct") | Some("enum")) {
                if let Some(n) = ident_of(&w[1]) {
                    if i + 3 < leaves.len() && is_punct(&leaves[i + 2], '<') && is_punct(&leaves[i + 3], '\'') {
                        lifetime_types.insert(n.clone());
                    }
                    types.insert(n);
                }
            }
        }
    }

    // Phase 1: collect.
    let mut infos: Vec<FnInfo> = Vec::new();
    let mut existing: HashSet<(String, String)> = HashSet::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut per_file: Vec<(PathBuf, Src, Vec<Def>)> = Vec::new();
    for f in &def_files {
        let src = Src::new(std::fs::read_to_string(f).unwrap());
        let ast = match syn::parse_file(&src.text) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("parse error {}: {e}", f.display());
                continue;
            }
        };
        let mut c = Collector {
            src: &src,
            file: f,
            module: module_of(&def_root, f),
            types: &types,
            keep: &keep,
            infos: &mut infos,
            defs: Vec::new(),
            existing: &mut existing,
            skipped: &mut skipped,
            parent: 0,
            next_parent: 0,
        };
        c.items(&ast.items);
        let defs = c.defs;
        per_file.push((f.clone(), src, defs));
    }
    // Names: one method name per type.
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, f) in infos.iter().enumerate() {
        groups.entry((f.recv.clone(), f.name.clone())).or_default().push(i);
    }
    let mut renamed = Vec::new();
    for ((recv, name), idx) in &groups {
        if existing.contains(&(recv.clone(), name.clone())) {
            for &i in idx {
                infos[i].keep_free = true;
                skipped.push(format!("{}: {} ({recv} has a method of that name)", infos[i].file.display(), name));
            }
        } else if idx.len() > 1 {
            for &i in idx {
                let m = infos[i].module.last().cloned().unwrap_or_default();
                infos[i].new_name = format!("{m}_{name}");
                renamed.push(format!("{recv}::{name} ({})", infos[i].file.display()));
            }
        }
    }
    // Same module name in two cores (gb/savestate.rs, gba/savestate.rs): add the core.
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for f in infos.iter().filter(|f| !f.keep_free) {
        *seen.entry((f.recv.clone(), f.new_name.clone())).or_default() += 1;
    }
    for f in infos.iter_mut().filter(|f| !f.keep_free) {
        if seen[&(f.recv.clone(), f.new_name.clone())] > 1 {
            f.new_name = format!("{}_{}", f.module.first().cloned().unwrap_or_default(), f.new_name);
        }
    }
    let mut check: HashSet<(String, String)> = existing.clone();
    for f in infos.iter().filter(|f| !f.keep_free) {
        if !check.insert((f.recv.clone(), f.new_name.clone())) {
            eprintln!("STILL COLLIDES: {}::{}", f.recv, f.new_name);
        }
    }
    eprintln!("{} functions become methods; {} renamed; {} skipped", infos.len(), renamed.len(), skipped.len());
    let mut by_recv: BTreeMap<String, usize> = BTreeMap::new();
    for f in &infos {
        *by_recv.entry(f.recv.clone()).or_default() += 1;
    }
    let mut report: Vec<String> = Vec::new();
    report.push(format!("receivers: {by_recv:?}"));
    report.extend(renamed.iter().map(|r| format!("renamed {r}")));
    report.extend(skipped.iter().map(|r| format!("skipped {r}")));

    // Phase 1: rewrite definitions.
    for (path, src, defs) in &per_file {
        if defs.is_empty() {
            continue;
        }
        let mut edits = Vec::new();
        // Leaf tokens in text order, so "the token before" is meaningful.
        let mut all = Vec::new();
        flat(src.text.parse::<TokenStream>().unwrap(), &mut all);
        let mut toks: Vec<TokenTree> = all.into_iter().filter(|t| !matches!(t, TokenTree::Group(_))).collect();
        toks.sort_by_key(|t| src.range(t).0);
        let ranges: Vec<(usize, usize)> = toks.iter().map(|t| src.range(t)).collect();
        let defs: Vec<&Def> = defs.iter().filter(|d| !infos[d.info_idx].keep_free).collect();
        for d in &defs {
            edits.push(Edit { start: d.arg.0, end: d.arg.1, text: d.self_text.clone() });
            let fi = &infos[d.info_idx];
            if fi.new_name != fi.name {
                edits.push(Edit { start: d.name.0, end: d.name.1, text: fi.new_name.clone() });
            }
            let Some(pn) = &d.pname else { continue };
            for (ti, t) in toks.iter().enumerate() {
                let (s, e) = ranges[ti];
                if s < d.body.0 || e > d.body.1 {
                    continue;
                }
                if ident_of(t).as_deref() != Some(pn.as_str()) {
                    continue;
                }
                // Not a field (`.x`), a macro variable (`$x`) or a field name (`x: v`).
                if ti > 0 {
                    let range = ti > 1 && is_punct(&toks[ti - 2], '.');
                    if is_punct(&toks[ti - 1], '.') && !range || is_punct(&toks[ti - 1], '$') {
                        continue;
                    }
                }
                // `x: v` is a field name, `x::y` a module.
                if ti + 1 < toks.len() && is_punct(&toks[ti + 1], ':') {
                    continue;
                }
                edits.push(Edit { start: s, end: e, text: "self".to_string() });
            }
        }
        // impl blocks around runs of the same receiver.
        let mut order: Vec<&Def> = defs.clone();
        order.sort_by_key(|d| d.item.0);
        for (n, d) in order.iter().enumerate() {
            let recv = &infos[d.info_idx].recv;
            let joins_prev = n > 0 && {
                let p = order[n - 1];
                infos[p.info_idx].recv == *recv
                    && p.parent == d.parent
                    && only_comments(&src.text[p.item.1..d.item.0])
            };
            let joins_next = n + 1 < order.len() && {
                let x = order[n + 1];
                infos[x.info_idx].recv == *recv
                    && x.parent == d.parent
                    && only_comments(&src.text[d.item.1..x.item.0])
            };
            if !joins_prev {
                let lt = if lifetime_types.contains(recv) { "<'_>" } else { "" };
                edits.push(Edit { start: d.item.0, end: d.item.0, text: format!("impl {recv}{lt} {{\n") });
            }
            if !joins_next {
                edits.push(Edit { start: d.item.1, end: d.item.1, text: "\n}".to_string() });
            }
        }
        if !dry {
            std::fs::write(path, apply(&src.text, edits)).unwrap();
        }
    }

    // Phase 2: calls, to a fixed point.
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, f) in infos.iter().enumerate().filter(|(_, f)| !f.keep_free) {
        by_name.entry(f.name.clone()).or_default().push(i);
    }
    // Free functions left in the defining crate, by top-level directory.
    let mut def_free: HashMap<String, HashSet<String>> = HashMap::new();
    for f in &def_files {
        let mut names = HashSet::new();
        if let Ok(ts) = std::fs::read_to_string(f).unwrap().parse::<TokenStream>() {
            fn_names(ts, true, &mut names);
        }
        if dry {
            for i in infos.iter().filter(|i| i.file == *f && !i.keep_free) {
                names.remove(&i.name);
            }
        }
        let dir = module_of(&def_root, f).first().cloned().unwrap_or_default();
        for n in names {
            def_free.entry(n).or_default().insert(dir.clone());
        }
    }
    let mut total = 0;
    for (di, dir) in dirs.iter().enumerate() {
        let mut files = Vec::new();
        rs_files(dir, &mut files);
        // Free functions this crate defines itself.
        let mut crate_fns = HashSet::new();
        if di > 0 {
            for f in &files {
                if let Ok(ts) = std::fs::read_to_string(f).unwrap().parse::<TokenStream>() {
                    fn_names(ts, true, &mut crate_fns);
                }
            }
        }
        for f in &files {
            for _round in 0..8 {
                let src = Src::new(std::fs::read_to_string(f).unwrap());
                let Ok(ts) = src.text.parse::<TokenStream>() else { break };
                let mut local_fns = HashSet::new();
                fn_names(ts.clone(), false, &mut local_fns);
                // Names bound as variables, parameters or closure arguments here.
                param_names(ts.clone(), &by_name, &mut local_fns);
                {
                    let mut all = Vec::new();
                    flat(ts.clone(), &mut all);
                    let mut lv: Vec<TokenTree> = all.into_iter().filter(|t| !matches!(t, TokenTree::Group(_))).collect();
                    lv.sort_by_key(|t| src.range(t).0);
                    for i in 0..lv.len() {
                        let Some(n) = ident_of(&lv[i]) else { continue };
                        if !by_name.contains_key(&n) {
                            continue;
                        }
                        let prev = if i > 0 { Some(&lv[i - 1]) } else { None };
                        let next = lv.get(i + 1);
                        let after_let = prev.is_some_and(|p| {
                            matches!(ident_of(p).as_deref(), Some("let") | Some("mut") | Some("for") | Some("ref"))
                                || is_punct(p, '|')
                        });
                        let closure_arg = next.is_some_and(|x| is_punct(x, '|'));
                        if after_let || closure_arg {
                            local_fns.insert(n);
                        }
                    }
                }
                if di == 0 {
                    for i in infos.iter().filter(|i| i.file == *f && !i.keep_free) {
                        local_fns.remove(&i.name);
                    }
                }
                let core_dir = if di == 0 { module_of(&def_root, f).first().cloned() } else { None };
                let mut ctx = CallCtx {
                    src: &src,
                    file: f,
                    in_def_crate: di == 0,
                    core_dir,
                    by_name: &by_name,
                    infos: &infos,
                    local_fns: &local_fns,
                    crate_fns: &crate_fns,
                    def_free: &def_free,
                    edits: Vec::new(),
                    report: &mut report,
                };
                ctx.scan(ts);
                let mut edits = ctx.edits;
                if edits.is_empty() {
                    break;
                }
                // Inner calls first; an outer call that overlaps waits for the next round.
                edits.sort_by_key(|e| e.end - e.start);
                let mut kept: Vec<Edit> = Vec::new();
                for e in edits {
                    if kept.iter().all(|k| e.end <= k.start || e.start >= k.end) {
                        kept.push(e);
                    }
                }
                total += kept.len();
                if dry {
                    break;
                }
                std::fs::write(f, apply(&src.text, kept)).unwrap();
            }
        }
    }
    eprintln!("{total} calls rewritten");
    let names: Vec<String> = infos
        .iter()
        .filter(|f| !f.keep_free)
        .map(|f| format!("{}\t{}\t{}\t{}", f.name, f.new_name, f.recv, f.module.join("::")))
        .collect();
    std::fs::write("methodize-names.tsv", names.join("\n") + "\n").unwrap();
    report.sort();
    report.dedup();
    std::fs::write("methodize-report.txt", report.join("\n") + "\n").unwrap();
}

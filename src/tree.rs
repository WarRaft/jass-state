//! A script's functions: what each calls, references, reads and sets, who
//! calls it, and its tree with the names that are its own taken out
//! (parameters and locals by their order, optionally the file's functions
//! and globals too), hashed, so two scripts' functions are matched by what
//! they do.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use jass_rs::ast::{BinOp, Expr, ExprKind, Stmt, TopLevel, UnaryOp};

/// How a tree is written.
#[derive(Clone, Copy)]
pub struct Options {
    /// The file's functions and globals taken out too.
    pub all: bool,
    pub inline: bool,
    pub nulls: bool,
}

/// A function of the file and what's known of it.
pub struct Function {
    pub name: String,
    pub line: usize,
    pub signature: String,
    pub calls: Vec<String>,
    pub api: Vec<String>,
    pub refs: Vec<String>,
    pub reads: Vec<String>,
    pub sets: Vec<String>,
    pub callers: Vec<String>,
    pub tree: String,
    pub hash: String,
    /// With `anonymize: all`, the file's names the tree took out, each
    /// with what it wrote (`G0`, `F1`), by that: two equal trees pair
    /// theirs ([`renames`]).
    pub names: Vec<(String, String)>,
}

/// A script's functions, in the file's order.
pub fn functions(text: &str, o: Options) -> Result<Vec<Function>, String> {
    functions_as(text, o, jass_rs::lexer::Dialect::detect(text))
}

/// [`functions`] of a script read as `dialect` (a map's `war3map.j`:
/// strict, the game's JASS, where `this` is a name).
pub fn functions_as(text: &str, o: Options, dialect: jass_rs::lexer::Dialect) -> Result<Vec<Function>, String> {
    let program = jass_rs::parse_with(text, dialect).map_err(|e| format!("{e:?}"))?;
    let mut decls = Vec::new();
    let mut globals = HashSet::new();
    collect(&program.items, &mut decls, &mut globals);
    let names: HashSet<String> = decls.iter().map(|f| f.sig.name.clone()).collect();
    let by_name: HashMap<&str, &jass_rs::ast::FunctionDecl> = decls.iter().map(|f| (f.sig.name.as_str(), *f)).collect();
    let mut out: Vec<Function> = Vec::new();
    for f in &decls {
        let own: HashSet<String> = f.sig.params.iter().map(|p| p.name.clone()).chain(locals(&f.body)).collect();
        let mut u = Uses::default();
        for s in &f.body {
            u.stmt(s, &own);
        }
        let (mut calls, mut api) = (Vec::new(), Vec::new());
        for c in u.calls {
            if names.contains(&c) { calls.push(c) } else { api.push(c) }
        }
        let mut w = Writer { o, file: &names, by_name: &by_name, own: HashMap::new(), globals: HashMap::new(), functions: HashMap::new(), depth: 0 };
        for p in &f.sig.params {
            let k = w.own.len();
            w.own.insert(p.name.clone(), format!("P{k}"));
        }
        let head = format!(
            "function takes {} returns {}",
            if f.sig.params.is_empty() { "nothing".to_string() } else { f.sig.params.iter().enumerate().map(|(i, p)| format!("{} P{i}", p.type_name)).collect::<Vec<_>>().join(", ") },
            f.sig.returns.as_deref().unwrap_or("nothing")
        );
        let mut lines = vec![head];
        w.block(&f.body, 1, &mut lines);
        let tree = lines.join("\n");
        let mut taken: Vec<(String, String)> = w.globals.into_iter().chain(w.functions).collect();
        taken.sort_by(|a, b| a.1.cmp(&b.1));
        out.push(Function {
            name: f.sig.name.clone(),
            line: f.sig.line + 1,
            signature: format!(
                "function {} takes {} returns {}",
                f.sig.name,
                if f.sig.params.is_empty() { "nothing".to_string() } else { f.sig.params.iter().map(|p| format!("{} {}", p.type_name, p.name)).collect::<Vec<_>>().join(", ") },
                f.sig.returns.as_deref().unwrap_or("nothing")
            ),
            calls,
            api,
            refs: u.refs,
            reads: u.reads.into_iter().filter(|g| !names.contains(g)).collect(),
            sets: u.sets,
            callers: Vec::new(),
            hash: hash(&tree),
            tree,
            names: taken,
        });
    }
    // Who calls or names each.
    let mut callers: HashMap<String, Vec<String>> = HashMap::new();
    for f in &out {
        for c in f.calls.iter().chain(&f.refs) {
            let l = callers.entry(c.clone()).or_default();
            if !l.contains(&f.name) {
                l.push(f.name.clone());
            }
        }
    }
    for f in &mut out {
        f.callers = callers.remove(&f.name).unwrap_or_default();
    }
    Ok(out)
}

fn hash(tree: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tree.hash(&mut h);
    format!("{:016x}", h.finish())
}

pub(crate) fn collect<'a>(items: &'a [TopLevel], decls: &mut Vec<&'a jass_rs::ast::FunctionDecl>, globals: &mut HashSet<String>) {
    for it in items {
        match it {
            TopLevel::Function(f) => decls.push(f),
            TopLevel::Globals(g) => globals.extend(g.iter().map(|g| g.name.clone())),
            TopLevel::Global(g) => {
                globals.insert(g.name.clone());
            }
            TopLevel::Library(l) => collect(&l.items, decls, globals),
            _ => {}
        }
    }
}

fn locals(body: &[Stmt]) -> Vec<String> {
    body.iter().filter_map(|s| if let Stmt::Local { name, .. } = s { Some(name.clone()) } else { None }).collect()
}

fn push(l: &mut Vec<String>, s: &str) {
    if !l.iter().any(|x| x == s) {
        l.push(s.to_string());
    }
}

#[derive(Default)]
struct Uses {
    calls: Vec<String>,
    refs: Vec<String>,
    reads: Vec<String>,
    sets: Vec<String>,
}

impl Uses {
    fn stmt(&mut self, s: &Stmt, own: &HashSet<String>) {
        match s {
            Stmt::Local { initializer, .. } => {
                if let Some(e) = initializer {
                    self.expr(e, own)
                }
            }
            Stmt::Set { name, index, value, .. } => {
                if !own.contains(name) {
                    push(&mut self.sets, name);
                }
                if let Some(i) = index {
                    self.expr(i, own)
                }
                self.expr(value, own);
            }
            Stmt::Call { name, args, .. } => {
                push(&mut self.calls, name);
                args.iter().for_each(|a| self.expr(a, own));
            }
            Stmt::If { branches, else_branch, .. } | Stmt::StaticIf { branches, else_branch, .. } => {
                for (c, b) in branches {
                    self.expr(c, own);
                    b.iter().for_each(|s| self.stmt(s, own));
                }
                else_branch.iter().flatten().for_each(|s| self.stmt(s, own));
            }
            Stmt::Loop { body, .. } => body.iter().for_each(|s| self.stmt(s, own)),
            Stmt::ExitWhen { cond, .. } => self.expr(cond, own),
            Stmt::Return { value, .. } => {
                if let Some(e) = value {
                    self.expr(e, own)
                }
            }
            Stmt::Debug { stmt, .. } => self.stmt(stmt, own),
            Stmt::SetMember { target, index, value, .. } => {
                self.expr(target, own);
                if let Some(i) = index {
                    self.expr(i, own)
                }
                self.expr(value, own);
            }
            Stmt::CallMethod { call, .. } => self.expr(call, own),
        }
    }

    fn expr(&mut self, e: &Expr, own: &HashSet<String>) {
        match &e.kind {
            ExprKind::Var(n) | ExprKind::ArrayAccess(n, _) if !own.contains(n) => push(&mut self.reads, n),
            ExprKind::Call(n, _) => push(&mut self.calls, n),
            ExprKind::FuncRef(n) => push(&mut self.refs, n),
            _ => {}
        }
        for c in e.children() {
            self.expr(c, own);
        }
    }
}

/// Writes a function's tree.
struct Writer<'a> {
    o: Options,
    file: &'a HashSet<String>,
    by_name: &'a HashMap<&'a str, &'a jass_rs::ast::FunctionDecl>,
    own: HashMap<String, String>,
    globals: HashMap<String, String>,
    functions: HashMap<String, String>,
    /// Inlining's depth (a chain of them; a cycle stops).
    depth: usize,
}

fn mk(kind: ExprKind) -> Expr {
    Expr::new(kind, parser_rs::Span::whole_line(0))
}

/// What a function taking nothing gives, when that's all it does: `return
/// e`, or guards and a last `return` (World Editor's conditions).
fn value_of(f: &jass_rs::ast::FunctionDecl) -> Option<Expr> {
    if !f.sig.params.is_empty() || f.sig.returns.is_none() {
        return None;
    }
    let body: Vec<&Stmt> = f.body.iter().collect();
    let (last, guards) = body.split_last()?;
    let Stmt::Return { value: Some(end), .. } = last else { return None };
    let mut chain = Vec::new();
    for g in guards {
        let Stmt::If { branches, else_branch: None, .. } = g else { return None };
        let [(c, then)] = branches.as_slice() else { return None };
        let [Stmt::Return { value: Some(Expr { kind: ExprKind::BoolLiteral(b), .. }), .. }] = then.as_slice() else { return None };
        chain.push((c.clone(), *b));
    }
    if chain.is_empty() {
        return Some(end.clone());
    }
    let ExprKind::BoolLiteral(_) = end.kind else { return None };
    let mut r = end.clone();
    for (c, b) in chain.into_iter().rev() {
        r = match (b, &r.kind) {
            (true, ExprKind::BoolLiteral(false)) => c,
            (true, _) => mk(ExprKind::Binary(Box::new(c), BinOp::Or, Box::new(r))),
            (false, ExprKind::BoolLiteral(true)) => mk(ExprKind::Unary(UnaryOp::Not, Box::new(c))),
            (false, _) => mk(ExprKind::Binary(Box::new(mk(ExprKind::Unary(UnaryOp::Not, Box::new(c)))), BinOp::And, Box::new(r))),
        };
    }
    Some(r)
}

fn op(o: BinOp) -> &'static str {
    match o {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Gt => ">",
        BinOp::Lt => "<",
        BinOp::GtEq => ">=",
        BinOp::LtEq => "<=",
        BinOp::And => "and",
        BinOp::Or => "or",
    }
}

impl Writer<'_> {
    fn var(&mut self, n: &str) -> String {
        if let Some(x) = self.own.get(n) {
            return x.clone();
        }
        if self.o.all && !self.file.contains(n) {
            let k = self.globals.len();
            return self.globals.entry(n.to_string()).or_insert_with(|| format!("G{k}")).clone();
        }
        n.to_string()
    }

    fn function(&mut self, n: &str) -> String {
        if self.o.all && self.file.contains(n) {
            let k = self.functions.len();
            return self.functions.entry(n.to_string()).or_insert_with(|| format!("F{k}")).clone();
        }
        n.to_string()
    }

    fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::IntLiteral(i) => i.to_string(),
            ExprKind::RealLiteral(r) => format!("{:?}", *r as f32),
            // A function's name as a string (`ExecuteFunc("F")`): its, taken out.
            ExprKind::StringLiteral(s) if self.o.all && self.file.contains(s.as_str()) => format!("{:?}", self.function(s)),
            ExprKind::StringLiteral(s) => format!("{s:?}"),
            ExprKind::BoolLiteral(b) => b.to_string(),
            ExprKind::Null => "null".into(),
            ExprKind::Var(n) => self.var(n),
            ExprKind::ArrayAccess(n, i) => format!("{}[{}]", self.var(n), self.expr(i)),
            ExprKind::Call(n, args) => {
                if self.o.inline && args.is_empty() && self.depth < 8 {
                    if let Some(v) = self.by_name.get(n.as_str()).and_then(|f| value_of(f)) {
                        self.depth += 1;
                        let s = self.expr(&v);
                        self.depth -= 1;
                        return s;
                    }
                }
                let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                format!("{}({})", self.function(n), a.join(", "))
            }
            ExprKind::FuncRef(n) => format!("function {}", self.function(n)),
            ExprKind::Unary(UnaryOp::Not, x) => match &x.kind {
                ExprKind::Unary(UnaryOp::Not, y) => self.expr(y),
                // A call inlined to a `not` comes back as text: `not (not x)`.
                _ => {
                    let inner = self.expr(x);
                    match inner.strip_prefix("(not ").and_then(|s| s.strip_suffix(')')) {
                        Some(y) => y.to_string(),
                        None => format!("(not {inner})"),
                    }
                }
            },
            ExprKind::Unary(UnaryOp::Neg, x) => format!("(-{})", self.expr(x)),
            ExprKind::Unary(UnaryOp::Plus, x) => self.expr(x),
            ExprKind::Binary(a, o, b) => format!("({} {} {})", self.expr(a), op(*o), self.expr(b)),
            ExprKind::This => "this".into(),
            ExprKind::ThisType => "thistype".into(),
            ExprKind::Super => "super".into(),
            ExprKind::Member(x, n) => format!("{}.{n}", self.expr(x)),
            ExprKind::MethodCall(x, n, args) => {
                let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                format!("{}.{n}({})", self.expr(x), a.join(", "))
            }
            ExprKind::Index(a, i) => format!("{}[{}]", self.expr(a), self.expr(i)),
        }
    }

    fn block(&mut self, body: &[Stmt], depth: usize, out: &mut Vec<String>) {
        let pad = "    ".repeat(depth);
        for s in body {
            match s {
                Stmt::Local { type_name, is_array, name, initializer, .. } => {
                    let k = self.own.len();
                    self.own.insert(name.clone(), format!("L{k}"));
                    // `= null` is the same as none unless nulls are kept.
                    let init = initializer.as_ref().filter(|e| self.o.nulls || e.kind != ExprKind::Null).map(|e| format!(" = {}", self.expr(e))).unwrap_or_default();
                    out.push(format!("{pad}local {type_name}{} L{k}{init}", if *is_array { " array" } else { "" }));
                }
                Stmt::Set { name, index, op: o, value, .. } => {
                    if !self.o.nulls && index.is_none() && o.is_none() && self.own.contains_key(name) && value.kind == ExprKind::Null {
                        continue;
                    }
                    let target = match index {
                        Some(i) => format!("{}[{}]", self.var(name), self.expr(i)),
                        None => self.var(name),
                    };
                    let v = self.expr(value);
                    let set = match o {
                        Some(o) => format!("{}=", op(*o)),
                        None => "=".into(),
                    };
                    out.push(format!("{pad}set {target} {set} {v}"));
                }
                Stmt::Call { name, args, .. } => {
                    let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                    out.push(format!("{pad}call {}({})", self.function(name), a.join(", ")));
                }
                Stmt::If { branches, else_branch, .. } | Stmt::StaticIf { branches, else_branch, .. } => {
                    for (i, (c, b)) in branches.iter().enumerate() {
                        let c = self.expr(c);
                        out.push(format!("{pad}{} {c} then", if i == 0 { "if" } else { "elseif" }));
                        self.block(b, depth + 1, out);
                    }
                    if let Some(e) = else_branch.as_ref().filter(|e| !e.is_empty()) {
                        out.push(format!("{pad}else"));
                        self.block(e, depth + 1, out);
                    }
                    out.push(format!("{pad}endif"));
                }
                Stmt::Loop { body, .. } => {
                    out.push(format!("{pad}loop"));
                    self.block(body, depth + 1, out);
                    out.push(format!("{pad}endloop"));
                }
                Stmt::ExitWhen { cond, .. } => {
                    let c = self.expr(cond);
                    out.push(format!("{pad}exitwhen {c}"));
                }
                Stmt::Return { value, .. } => {
                    let v = value.as_ref().map(|e| format!(" {}", self.expr(e))).unwrap_or_default();
                    out.push(format!("{pad}return{v}"));
                }
                Stmt::Debug { stmt, .. } => {
                    let mut inner = Vec::new();
                    self.block(std::slice::from_ref(&**stmt), depth, &mut inner);
                    out.extend(inner.into_iter().map(|l| format!("{pad}debug {}", l.trim_start())));
                }
                Stmt::SetMember { target, index, value, .. } => {
                    let t = self.expr(target);
                    let i = index.as_ref().map(|i| format!("[{}]", self.expr(i))).unwrap_or_default();
                    let v = self.expr(value);
                    out.push(format!("{pad}set {t}{i} = {v}"));
                }
                Stmt::CallMethod { call, .. } => {
                    let c = self.expr(call);
                    out.push(format!("{pad}call {c}"));
                }
            }
        }
    }
}

/// Lines of `a` and `b` as a unified difference's (`-`, `+`, ` `).
pub fn line_diff(a: &str, b: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    if a.len() * b.len() > 4_000_000 {
        return vec!["(too long to compare line by line)".into()];
    }
    // The longest common subsequence, from the end.
    let mut l = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            l[i][j] = if a[i] == b[j] { l[i + 1][j + 1] + 1 } else { l[i + 1][j].max(l[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push(format!(" {}", a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || l[i + 1][j] >= l[i][j + 1]) {
            out.push(format!("-{}", a[i]));
            i += 1;
        } else {
            out.push(format!("+{}", b[j]));
            j += 1;
        }
    }
    out
}


/// A program of jass-vm (`war3map.jvm`) by functions: each with its
/// operations as its tree (what they name by its name, not its number in
/// the program: two builds' numbers differ), and its globals, each with
/// its type. The function setting the globals' values is `(globals)`.
#[allow(clippy::type_complexity)]
pub fn program_functions(program: &[u8]) -> Result<(Vec<Function>, HashMap<String, String>), String> {
    use jass_vm::vm::{Op, Program, Ty};
    let p = Program::read(program)?;
    let class = |c: u32| p.classes.get(c as usize).map_or("?", |c| c.name.as_str());
    let ty = |t: Ty| match t {
        Ty::Object(c) => class(c).to_string(),
        t => format!("{t:?}").to_lowercase(),
    };
    let tys = |l: &[Ty]| l.iter().map(|&t| ty(t)).collect::<Vec<_>>().join(", ");
    let name = |f: u32| if f == p.init { "(globals)" } else { p.functions.get(f as usize).map_or("?", |f| f.name.as_str()) };
    let global = |g: u32| p.globals.get(g as usize).map_or("?", |g| g.name.as_str());
    let op = |o: &Op| match *o {
        Op::Str { d, s } => format!("Str {d} {:?}", p.strings.get(s as usize).map(|s| String::from_utf8_lossy(s))),
        Op::Code { d, f } => format!("Code {d} {}", name(f)),
        Op::Global { d, g } => format!("Global {d} {}", global(g)),
        Op::SetGlobal { g, s } => format!("SetGlobal {} {s}", global(g)),
        Op::GlobalArray { d, g, i } => format!("GlobalArray {d} {} {i}", global(g)),
        Op::SetGlobalArray { g, i, s } => format!("SetGlobalArray {} {i} {s}", global(g)),
        Op::Call { f, args, d } => format!("Call {} {args} {d}", name(f)),
        Op::Native { n, args, d } => format!("Native {} {args} {d}", p.natives.get(n as usize).map_or("?", |n| n.name.as_str())),
        Op::New { d, class: c } => format!("New {d} {}", class(c)),
        Op::Cast { d, s, class: c } => format!("Cast {d} {s} {}", class(c)),
        Op::At { d, family, i } => format!("At {d} {} {i}", p.classes.iter().find(|c| c.family == family).map_or("?", |c| c.name.as_str())),
        o => format!("{o:?}"),
    };
    let functions = p.functions.iter().enumerate().map(|(i, f)| {
        let signature = format!("{} takes {} returns {}", name(i as u32), tys(&f.params), ty(f.returns));
        let mut tree = format!("({}) {}; {}; {}\n", tys(&f.params), ty(f.returns), tys(&f.regs), tys(&f.arrays));
        for o in &f.code {
            tree += &op(o);
            tree.push('\n');
        }
        let hash = hash(&tree);
        Function { name: name(i as u32).to_string(), line: f.lines.first().copied().unwrap_or(0) as usize, signature, calls: Vec::new(), api: Vec::new(), refs: Vec::new(), reads: Vec::new(), sets: Vec::new(), callers: Vec::new(), tree, hash, names: Vec::new() }
    });
    let globals = p.globals.iter().map(|g| (g.name.clone(), format!("{}{}", ty(g.ty), if g.array { " array" } else { "" }))).collect();
    Ok((functions.collect(), globals))
}

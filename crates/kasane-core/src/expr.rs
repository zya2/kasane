//! Expression engine: a small deterministic DSL evaluated per
//! property (AE-style). Supported:
//! `time` (seconds), `frame`, `value`, `fps`, `width`, `height`,
//! `wiggle(freq, amp[, seed])`, `loopOut("cycle"|"pingpong")`,
//! `loopIn(...)`, `sin/cos/tan/abs/sqrt/floor/ceil/round`,
//! `min/max/clamp(x,lo,hi)/linear(t,t0,t1,v0,v1)`,
//! `thisLayer.position.x`, `parent.position.y`,
//! `layer("名前").opacity` (groups: position/anchor/scale/
//! rotation + x/y/z, opacity, volume).
//! Evaluation is a pure function of (project, comp, layer, path,
//! frame): preview and export agree bit for bit. Cycles and
//! errors fall back to the keyframed value at render time and are
//! reported by `validate_expression` / `eval_property` for the UI.

use crate::model::{Composition, Id, Layer, Project, PropPath};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(char),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).map(|d| d.is_ascii_digit()).unwrap_or(false)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok::Num(text.parse().map_err(|_| format!("数値が不正です: {text}"))?));
        } else if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != quote {
                i += 1;
            }
            if i >= chars.len() {
                return Err("文字列が閉じていません".into());
            }
            out.push(Tok::Str(chars[start..i].iter().collect()));
            i += 1;
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                i += 1;
            }
            out.push(Tok::Ident(chars[start..i].iter().collect()));
        } else if "+-*/%(),.".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return Err(format!("使えない文字です: {c}"));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
enum Ast {
    Num(f64),
    Str(String),
    Var(String),
    /// layer("name") / thisLayer / parent, then property chain.
    Ref { layer: Option<String>, parent: bool, chain: Vec<String> },
    Call(String, Vec<Ast>),
    Bin(Box<Ast>, char, Box<Ast>),
    Neg(Box<Ast>),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }
    fn expect_op(&mut self, op: char) -> Result<(), String> {
        match self.next() {
            Some(Tok::Op(c)) if c == op => Ok(()),
            other => Err(format!("'{op}' が必要です（{other:?}）")),
        }
    }
    fn parse_expr(&mut self) -> Result<Ast, String> {
        let mut lhs = self.parse_term()?;
        while matches!(self.peek(), Some(Tok::Op('+')) | Some(Tok::Op('-'))) {
            let op = match self.next() {
                Some(Tok::Op(c)) => c,
                _ => unreachable!(),
            };
            let rhs = self.parse_term()?;
            lhs = Ast::Bin(Box::new(lhs), op, Box::new(rhs));
        }
        Ok(lhs)
    }
    fn parse_term(&mut self) -> Result<Ast, String> {
        let mut lhs = self.parse_factor()?;
        while matches!(self.peek(), Some(Tok::Op('*')) | Some(Tok::Op('/')) | Some(Tok::Op('%'))) {
            let op = match self.next() {
                Some(Tok::Op(c)) => c,
                _ => unreachable!(),
            };
            let rhs = self.parse_factor()?;
            lhs = Ast::Bin(Box::new(lhs), op, Box::new(rhs));
        }
        Ok(lhs)
    }
    fn parse_factor(&mut self) -> Result<Ast, String> {
        if matches!(self.peek(), Some(Tok::Op('-'))) {
            self.next();
            return Ok(Ast::Neg(Box::new(self.parse_factor()?)));
        }
        if matches!(self.peek(), Some(Tok::Op('+'))) {
            self.next();
            return self.parse_factor();
        }
        self.parse_atom()
    }
    fn parse_atom(&mut self) -> Result<Ast, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(Ast::Num(n)),
            Some(Tok::Str(s)) => Ok(Ast::Str(s)),
            Some(Tok::Op('(')) => {
                let e = self.parse_expr()?;
                self.expect_op(')')?;
                Ok(e)
            }
            Some(Tok::Ident(name)) => {
                // layer("name").chain / thisLayer.chain / parent.chain
                if name == "layer" && matches!(self.peek(), Some(Tok::Op('('))) {
                    self.next();
                    let layer_name = match self.next() {
                        Some(Tok::Str(s)) => s,
                        _ => return Err("layer(\"名前\") の形式で書いてください".into()),
                    };
                    self.expect_op(')')?;
                    let chain = self.parse_chain()?;
                    return Ok(Ast::Ref { layer: Some(layer_name), parent: false, chain });
                }
                if (name == "thisLayer" || name == "parent")
                    && matches!(self.peek(), Some(Tok::Op('.')))
                {
                    let chain = self.parse_chain()?;
                    return Ok(Ast::Ref {
                        layer: None,
                        parent: name == "parent",
                        chain,
                    });
                }
                if matches!(self.peek(), Some(Tok::Op('('))) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Tok::Op(')'))) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek(), Some(Tok::Op(','))) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect_op(')')?;
                    return Ok(Ast::Call(name, args));
                }
                Ok(Ast::Var(name))
            }
            other => Err(format!("式が不正です（{other:?}）")),
        }
    }
    fn parse_chain(&mut self) -> Result<Vec<String>, String> {
        let mut chain = Vec::new();
        while matches!(self.peek(), Some(Tok::Op('.'))) {
            self.next();
            match self.next() {
                Some(Tok::Ident(s)) => chain.push(s),
                _ => return Err("'.' の後にプロパティ名が必要です".into()),
            }
        }
        if chain.is_empty() {
            return Err("プロパティを指定してください（例: .position.x）".into());
        }
        Ok(chain)
    }
}

fn parse(src: &str) -> Result<Ast, String> {
    let toks = tokenize(src)?;
    if toks.is_empty() {
        return Err("式が空です".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let ast = p.parse_expr()?;
    if p.pos != p.toks.len() {
        return Err("式の末尾に余分な文字があります".into());
    }
    Ok(ast)
}

const FUNCTIONS: &[&str] = &[
    "wiggle", "loopOut", "loopIn", "sin", "cos", "tan", "abs", "sqrt", "floor", "ceil",
    "round", "min", "max", "clamp", "linear", "ease", "random",
];
const VARS: &[&str] = &["time", "frame", "value", "fps", "width", "height", "pi"];

fn check_ast(ast: &Ast) -> Result<(), String> {
    match ast {
        Ast::Num(_) | Ast::Str(_) => Ok(()),
        Ast::Var(name) => {
            if VARS.contains(&name.as_str()) {
                Ok(())
            } else {
                Err(format!("不明な変数です: {name}"))
            }
        }
        Ast::Ref { chain, .. } => {
            resolve_chain(chain).map(|_| ())
        }
        Ast::Call(name, args) => {
            if !FUNCTIONS.contains(&name.as_str()) {
                return Err(format!("不明な関数です: {name}"));
            }
            for a in args {
                check_ast(a)?;
            }
            Ok(())
        }
        Ast::Bin(a, _, b) => {
            check_ast(a)?;
            check_ast(b)
        }
        Ast::Neg(a) => check_ast(a),
    }
}

/// Syntax/name check for the UI (does not need a project).
pub fn validate_expression(src: &str) -> Result<(), String> {
    let ast = parse(src)?;
    check_ast(&ast)
}

fn resolve_chain(chain: &[String]) -> Result<PropPath, String> {
    let axis = |s: &str| -> Result<usize, String> {
        match s {
            "x" | "X" => Ok(0),
            "y" | "Y" => Ok(1),
            "z" | "Z" => Ok(2),
            _ => Err(format!("軸は x/y/z です: {s}")),
        }
    };
    match chain.first().map(|s| s.as_str()) {
        Some("position") => Ok(PropPath::Position(axis(chain.get(1).map(|s| s.as_str()).unwrap_or("x"))?)),
        Some("anchor") | Some("anchorPoint") => {
            Ok(PropPath::Anchor(axis(chain.get(1).map(|s| s.as_str()).unwrap_or("x"))?))
        }
        Some("scale") => Ok(PropPath::Scale(axis(chain.get(1).map(|s| s.as_str()).unwrap_or("x"))?)),
        Some("rotation") => {
            Ok(PropPath::Rotation(axis(chain.get(1).map(|s| s.as_str()).unwrap_or("z"))?))
        }
        Some("opacity") => Ok(PropPath::Opacity),
        Some("volume") => Ok(PropPath::Volume),
        Some(other) => Err(format!("不明なプロパティです: {other}")),
        None => Err("プロパティを指定してください".into()),
    }
}

struct Ctx<'a> {
    project: &'a Project,
    comp: &'a Composition,
    layer: &'a Layer,
    path: PropPath,
    t: f64,
    visiting: Vec<(Id, Id, String)>,
}

impl Ctx<'_> {
    fn base_value(&self) -> f64 {
        self.layer.prop(self.path).map(|p| p.eval(self.t)).unwrap_or(0.0)
    }
    fn seed(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325 ^ self.layer.id.wrapping_mul(0x100000001b3);
        for b in self.path.label().bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }
}

fn hash01(seed: u64, n: i64) -> f64 {
    let mut h = seed ^ (n as u64).wrapping_mul(0x9e3779b97f4a7c15);
    h ^= h >> 29;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 32;
    (h % 1_000_000) as f64 / 500_000.0 - 1.0
}

/// Smooth 1D value noise in [-1, 1], deterministic.
fn noise(seed: u64, x: f64) -> f64 {
    let i = x.floor();
    let f = x - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash01(seed, i as i64);
    let b = hash01(seed, i as i64 + 1);
    a + (b - a) * u
}

fn loop_mapped_time(layer: &Layer, path: PropPath, t: f64, mode: &str, out: bool) -> f64 {
    let Some(prop) = layer.prop(path) else { return t };
    if prop.keyframes.len() < 2 {
        return t;
    }
    let first = prop.keyframes.first().unwrap().time;
    let last = prop.keyframes.last().unwrap().time;
    let span = last - first;
    if span <= 1e-9 {
        return t;
    }
    let beyond = if out { t > last } else { t < first };
    if !beyond {
        return t;
    }
    let rel = if out { t - first } else { t - last };
    match mode {
        "pingpong" => {
            let cycle = span * 2.0;
            let mut m = rel % cycle;
            if m < 0.0 {
                m += cycle;
            }
            if m <= span {
                first + m
            } else {
                first + (cycle - m)
            }
        }
        _ => {
            // cycle
            let mut m = rel % span;
            if m < 0.0 {
                m += span;
            }
            first + m
        }
    }
}

fn eval_ast(ast: &Ast, ctx: &mut Ctx) -> Result<f64, String> {
    match ast {
        Ast::Num(n) => Ok(*n),
        Ast::Str(_) => Err("文字列は数値として使えません".into()),
        Ast::Var(name) => match name.as_str() {
            "time" => Ok(ctx.t / ctx.comp.fps.max(0.001)),
            "frame" => Ok(ctx.t),
            "value" => Ok(ctx.base_value()),
            "fps" => Ok(ctx.comp.fps),
            "width" => Ok(ctx.comp.width as f64),
            "height" => Ok(ctx.comp.height as f64),
            "pi" => Ok(std::f64::consts::PI),
            _ => Err(format!("不明な変数です: {name}")),
        },
        Ast::Neg(a) => Ok(-eval_ast(a, ctx)?),
        Ast::Bin(a, op, b) => {
            let x = eval_ast(a, ctx)?;
            let y = eval_ast(b, ctx)?;
            let r = match op {
                '+' => x + y,
                '-' => x - y,
                '*' => x * y,
                '/' => {
                    if y.abs() < 1e-12 {
                        return Err("0で割っています".into());
                    }
                    x / y
                }
                '%' => {
                    if y.abs() < 1e-12 {
                        return Err("0で割っています".into());
                    }
                    x % y
                }
                _ => return Err(format!("不明な演算子です: {op}")),
            };
            Ok(r)
        }
        Ast::Ref { layer, parent, chain } => {
            let target: &Layer = if *parent {
                let pid = ctx.layer.parent.ok_or("親レイヤーがありません")?;
                ctx.comp.layer(pid).ok_or("親レイヤーが見つかりません")?
            } else if let Some(name) = layer {
                ctx.comp
                    .layers
                    .iter()
                    .find(|l| &l.name == name)
                    .ok_or_else(|| format!("レイヤーが見つかりません: {name}"))?
            } else {
                ctx.layer
            };
            let path = resolve_chain(chain)?;
            eval_property_inner(ctx.project, ctx.comp, target, path, ctx.t, &mut ctx.visiting)
        }
        Ast::Call(name, args) => {
            let num = |i: usize, ctx: &mut Ctx| -> Result<f64, String> {
                args.get(i)
                    .ok_or_else(|| format!("{name} の引数が足りません"))
                    .and_then(|a| eval_ast(a, ctx))
            };
            match name.as_str() {
                "wiggle" => {
                    let freq = num(0, ctx)?;
                    let amp = num(1, ctx)?;
                    let extra = if args.len() > 2 { num(2, ctx)? as u64 } else { 0 };
                    let time_sec = ctx.t / ctx.comp.fps.max(0.001);
                    Ok(ctx.base_value() + noise(ctx.seed() ^ extra.wrapping_mul(0x2545f491), time_sec * freq) * amp)
                }
                "loopOut" | "loopIn" => {
                    let mode = match args.first() {
                        Some(Ast::Str(s)) => s.as_str(),
                        None => "cycle",
                        _ => return Err("loopOut(\"cycle\") の形式で書いてください".into()),
                    };
                    if mode != "cycle" && mode != "pingpong" {
                        return Err(format!("loopOut の種類は cycle / pingpong です: {mode}"));
                    }
                    let mapped = loop_mapped_time(ctx.layer, ctx.path, ctx.t, mode, name == "loopOut");
                    Ok(ctx.layer.prop(ctx.path).map(|p| p.eval(mapped)).unwrap_or(0.0))
                }
                "sin" => Ok(num(0, ctx)?.sin()),
                "cos" => Ok(num(0, ctx)?.cos()),
                "tan" => Ok(num(0, ctx)?.tan()),
                "abs" => Ok(num(0, ctx)?.abs()),
                "sqrt" => Ok(num(0, ctx)?.max(0.0).sqrt()),
                "floor" => Ok(num(0, ctx)?.floor()),
                "ceil" => Ok(num(0, ctx)?.ceil()),
                "round" => Ok(num(0, ctx)?.round()),
                "min" => Ok(num(0, ctx)?.min(num(1, ctx)?)),
                "max" => Ok(num(0, ctx)?.max(num(1, ctx)?)),
                "clamp" => {
                    let x = num(0, ctx)?;
                    let lo = num(1, ctx)?;
                    let hi = num(2, ctx)?;
                    Ok(x.clamp(lo.min(hi), lo.max(hi)))
                }
                "linear" | "ease" => {
                    let t = num(0, ctx)?;
                    let t0 = num(1, ctx)?;
                    let t1 = num(2, ctx)?;
                    let v0 = num(3, ctx)?;
                    let v1 = num(4, ctx)?;
                    if (t1 - t0).abs() < 1e-12 {
                        return Ok(v1);
                    }
                    let mut u = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                    if name == "ease" {
                        u = u * u * (3.0 - 2.0 * u);
                    }
                    Ok(v0 + (v1 - v0) * u)
                }
                "random" => {
                    let seed = if args.is_empty() { 0 } else { num(0, ctx)? as u64 };
                    Ok((hash01(ctx.seed() ^ seed, ctx.t.floor() as i64) + 1.0) / 2.0)
                }
                _ => Err(format!("不明な関数です: {name}")),
            }
        }
    }
}

fn eval_property_inner(
    project: &Project,
    comp: &Composition,
    layer: &Layer,
    path: PropPath,
    t: f64,
    visiting: &mut Vec<(Id, Id, String)>,
) -> Result<f64, String> {
    let prop = layer.prop(path).ok_or("プロパティがありません")?;
    let Some(src) = prop.expression.as_deref().filter(|s| !s.trim().is_empty()) else {
        return Ok(prop.eval(t));
    };
    let key = (comp.id, layer.id, format!("{path:?}"));
    if visiting.contains(&key) {
        return Err("エクスプレッションが循環参照しています".into());
    }
    visiting.push(key);
    let result = parse(src).and_then(|ast| {
        check_ast(&ast)?;
        let mut ctx = Ctx {
            project,
            comp,
            layer,
            path,
            t,
            visiting: std::mem::take(visiting),
        };
        let r = eval_ast(&ast, &mut ctx);
        *visiting = ctx.visiting;
        r
    });
    visiting.pop();
    let v = result?;
    if !v.is_finite() {
        return Err("エクスプレッションの結果が有限ではありません".into());
    }
    Ok(v)
}

/// Evaluate one property including its expression (UI display and
/// error reporting). Errors are returned, not hidden.
pub fn eval_property(
    project: &Project,
    comp_id: Id,
    layer_id: Id,
    path: PropPath,
    t: f64,
) -> Result<f64, String> {
    let comp = project.comp(comp_id).ok_or("コンポジションがありません")?;
    let layer = comp.layer(layer_id).ok_or("レイヤーがありません")?;
    eval_property_inner(project, comp, layer, path, t, &mut Vec::new())
}

pub fn comp_has_expressions(comp: &Composition) -> bool {
    comp.layers.iter().any(|l| {
        l.all_prop_paths().iter().any(|p| {
            l.prop(*p)
                .and_then(|prop| prop.expression.as_deref())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
        })
    })
}

/// Return a clone of `project` where every expression in `comp_id`
/// is baked into a static value at frame `t`. Renderers call this
/// so the whole existing pipeline (transforms, effects, audio)
/// sees expression results without knowing about expressions.
/// Expression errors fall back to the keyframed value.
pub fn project_with_expressions(project: &Project, comp_id: Id, t: f64) -> Project {
    let mut out = project.clone();
    let Some(comp) = project.comp(comp_id) else {
        return out;
    };
    if !comp_has_expressions(comp) {
        return out;
    }
    // Evaluate against the original first (references must see
    // other expressions, not half-baked values).
    let mut baked: Vec<(Id, PropPath, f64)> = Vec::new();
    for layer in &comp.layers {
        for path in layer.all_prop_paths() {
            let has = layer
                .prop(path)
                .and_then(|p| p.expression.as_deref())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if has {
                let v = eval_property_inner(project, comp, layer, path, t, &mut Vec::new())
                    .unwrap_or_else(|_| layer.prop(path).map(|p| p.eval(t)).unwrap_or(0.0));
                baked.push((layer.id, path, v));
            }
        }
    }
    if let Some(comp_mut) = out.comp_mut(comp_id) {
        for (layer_id, path, v) in baked {
            if let Some(layer) = comp_mut.layer_mut(layer_id) {
                if let Some(prop) = layer.prop_mut(path) {
                    prop.value = v;
                    prop.animated = false;
                    prop.expression = None;
                }
            }
        }
    }
    out
}

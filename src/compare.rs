//! Two map scripts' states compared ([`compare`]): the names one has for
//! what the other names otherwise ([`renames`]), a build's machinery left
//! out, struct instances paired ([`families`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::host::State;
use crate::tree::{Function, Options, collect, functions_as, line_diff};

/// The names the map script `there` (strict JASS, as jass_state runs it)
/// has for what `here` names otherwise
/// (there → here): a name declared in one only, paired with one declared
/// in the other only by the functions whose trees are the same with the
/// file's names taken out (`anonymize: all`): a function of either name
/// in both, or the one function of its tree among those in one only; their
/// trees' names paired by place, each name with the one it's paired with
/// most, both ways; among functions of one tree that aren't told apart
/// so, a name alike but for its underscores (JassHelper's private
/// `Lib__x` and `Lib_x`); in rounds, a pair found telling the functions
/// it names apart, till nothing new is found; last, of the names left, one
/// alike but for its underscores, the only one so on each side.
pub fn renames(here: &str, there: &str) -> Result<HashMap<String, String>, String> {
    let o = Options { all: true, inline: false, nulls: false };
    let strict = jass_rs::lexer::Dialect::Strict;
    let (a, b) = (functions_as(here, o, strict)?, functions_as(there, o, strict)?);
    let (da, db) = (declared(here)?, declared(there)?);
    // A name with its runs of `_` as one: JassHelper's private names
    // (`Lib__x`, `Lib___x`) and others' (`Lib_x`) alike.
    let loose = |n: &str| -> String {
        let mut o = String::with_capacity(n.len());
        for c in n.chars() {
            if !(c == '_' && o.ends_with('_')) {
                o.push(c);
            }
        }
        o
    };
    let mut map: HashMap<String, String> = HashMap::new();
    // Rounds: what's paired tells more functions apart, till nothing new.
    for _ in 0..8 {
        let same = |fb: &Function| map.get(&fb.name).cloned().unwrap_or_else(|| fb.name.clone());
        let mut votes: HashMap<(&str, &str), usize> = HashMap::new();
        let mut by_hash: HashMap<&str, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (i, f) in a.iter().enumerate() {
            by_hash.entry(f.hash.as_str()).or_default().0.push(i);
        }
        for (j, f) in b.iter().enumerate() {
            by_hash.entry(f.hash.as_str()).or_default().1.push(j);
        }
        for (la, lb) in by_hash.values() {
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            // The same function: its name, or the one it's paired with.
            for &i in la {
                if let Some(&j) = lb.iter().find(|&&j| same(&b[j]) == a[i].name) {
                    pairs.push((i, j));
                }
            }
            let (ra, rb): (Vec<usize>, Vec<usize>) = (la.iter().copied().filter(|i| !pairs.iter().any(|p| p.0 == *i) && !db.contains(&a[*i].name)).collect(), lb.iter().copied().filter(|j| !pairs.iter().any(|p| p.1 == *j) && !da.contains(&b[*j].name) && !map.contains_key(&b[*j].name)).collect());
            if ra.len() == 1 && rb.len() == 1 {
                // The one of its tree in each script only.
                pairs.push((ra[0], rb[0]));
            } else {
                // Else by their names but for underscores, each alone so.
                let key = |n: &str| loose(n);
                for &i in &ra {
                    let k = key(&a[i].name);
                    let ka: Vec<&usize> = ra.iter().filter(|&&x| key(&a[x].name) == k).collect();
                    let kb: Vec<&usize> = rb.iter().filter(|&&y| key(&b[y].name) == k).collect();
                    if ka.len() == 1 && kb.len() == 1 {
                        pairs.push((i, *kb[0]));
                    }
                }
            }
            for (i, j) in pairs {
                *votes.entry((b[j].name.as_str(), a[i].name.as_str())).or_default() += 1;
                let theirs: HashMap<&str, &str> = b[j].names.iter().map(|(n, x)| (x.as_str(), n.as_str())).collect();
                for (n, x) in &a[i].names {
                    if let Some(t) = theirs.get(x.as_str()) {
                        *votes.entry((*t, n.as_str())).or_default() += 1;
                    }
                }
            }
        }
        // Each one's best, both ways; a name either script declares stays.
        let mut best_b: HashMap<&str, (&str, usize)> = HashMap::new();
        let mut best_a: HashMap<&str, (&str, usize)> = HashMap::new();
        let mut ordered: Vec<(&(&str, &str), &usize)> = votes.iter().filter(|((t, n), _)| t != n && !da.contains(*t) && !db.contains(*n)).collect();
        ordered.sort();
        for (&(t, n), &k) in ordered {
            if best_b.get(t).is_none_or(|b| k > b.1) {
                best_b.insert(t, (n, k));
            }
            if best_a.get(n).is_none_or(|b| k > b.1) {
                best_a.insert(n, (t, k));
            }
        }
        let next: HashMap<String, String> = best_b.into_iter().filter(|(t, (n, _))| best_a.get(n).is_some_and(|b| b.0 == *t)).map(|(t, (n, _))| (t.to_string(), n.to_string())).collect();
        if next == map {
            break;
        }
        map = next;
    }
    // What no function told: a name alike but for its underscores, the
    // only one so on each side of those declared in one script only, a
    // function's with a function's, a global's with a global's.
    let (fa, fb): (HashSet<&str>, HashSet<&str>) = (a.iter().map(|f| f.name.as_str()).collect(), b.iter().map(|f| f.name.as_str()).collect());
    let paired: HashSet<&String> = map.values().collect();
    let mut left_a: HashMap<(String, bool), Vec<&String>> = HashMap::new();
    for n in da.iter().filter(|n| !db.contains(*n) && !paired.contains(n)) {
        left_a.entry((loose(n), fa.contains(n.as_str()))).or_default().push(n);
    }
    let mut left_b: HashMap<(String, bool), Vec<&String>> = HashMap::new();
    for n in db.iter().filter(|n| !da.contains(*n) && !map.contains_key(*n)) {
        left_b.entry((loose(n), fb.contains(n.as_str()))).or_default().push(n);
    }
    for (k, l) in &left_a {
        if let (1, Some(m)) = (l.len(), left_b.get(k).filter(|m| m.len() == 1)) {
            map.insert(m[0].clone(), l[0].clone());
        }
    }
    Ok(map)
}

/// The names a script declares: its functions and globals.
fn declared(text: &str) -> Result<HashSet<String>, String> {
    let program = jass_rs::parse(text).map_err(|e| format!("{e:?}"))?;
    let mut decls = Vec::new();
    let mut globals = HashSet::new();
    collect(&program.items, &mut decls, &mut globals);
    globals.extend(decls.iter().map(|f| f.sig.name.clone()));
    Ok(globals)
}

/// `s` with its names as `map` has them: outside strings, and a string
/// that's one whole.
pub(crate) fn renamed(s: &str, map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    let mut quoted = false;
    while i < b.len() {
        let c = b[i];
        if quoted {
            // A character of more bytes whole.
            let n = s[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&s[i..i + n]);
            if c == b'\\' && i + 1 < b.len() {
                let m = s[i + 1..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&s[i + 1..i + 1 + m]);
                i += m;
            } else if c == b'"' {
                quoted = false;
            }
            i += n;
        } else if c == b'"' {
            // A string that's a name whole (`ExecuteFunc("F")`): its as well.
            let end = s[i + 1..].find(['"', '\\']).map(|e| i + 1 + e);
            if let Some(e) = end.filter(|&e| b[e] == b'"')
                && let Some(n) = map.get(&s[i + 1..e])
            {
                out.push('"');
                out.push_str(n);
                out.push('"');
                i = e + 1;
                continue;
            }
            quoted = true;
            out.push('"');
            i += 1;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &s[start..i];
            out.push_str(map.get(w).map(String::as_str).unwrap_or(w));
        } else {
            // A character of more bytes whole.
            let n = s[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&s[i..i + n]);
            i += n;
        }
    }
    out
}

impl State {
    /// The state with its script's names as `map` has them.
    pub fn renamed(&self, map: &HashMap<String, String>) -> State {
        if map.is_empty() {
            return self.clone();
        }
        State {
            objects: self.objects.iter().map(|(n, c)| (renamed(n, map), c.iter().map(|c| renamed(c, map)).collect())).collect(),
            world: self.world.iter().map(|c| renamed(c, map)).collect(),
            globals: self.globals.iter().map(|(n, v)| (renamed(n, map), renamed(v, map))).collect(),
            problems: self.problems.clone(),
            pending: self.pending,
        }
    }
}

/// A global of a build's machinery, not the map's: JassHelper's free
/// lists and types (`si__`), methods' triggers and actions (`st__`,
/// `sa__`), arguments and results (`f__`), its own (`jasshelper__`), and
/// wc3-build's (`wcb__`); an object named by one, or made of a function
/// of it, too ([`machinery_object`]).
pub fn machinery(name: &str) -> bool {
    ["si__", "st__", "sa__", "f__", "jasshelper__", "wcb__"].iter().any(|p| name.starts_with(p))
}

/// An object of a build's machinery: named by a global of it, or made of
/// a function of it (`Condition(function sa__S_m)`).
pub fn machinery_object(name: &str) -> bool {
    machinery(name) || name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(machinery)
}

/// An object's name without the number telling it from those made alike
/// (`CreateTrigger() #10`).
fn base_name(n: &str) -> &str {
    match n.rsplit_once(" #") {
        Some((b, k)) if !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()) => b,
        _ => n,
    }
}

/// Two states compared: objects in one only, objects with other calls
/// (each `[here's name, there's]`, a diff), calls on nothing in one more
/// times (`[call, how many more here]`), globals of other values (`[name,
/// here, there]`). Objects made alike (`X #1`, `X #2`) are paired by what
/// was done with them, whatever their numbers, and globals holding them
/// by that.
/// Struct instances (with `families`, [`families`]) are paired by the
/// order they were made in and what their fields hold, so one made in one
/// only is that, not every later one renumbered: their fields compared
/// through that pairing, a field or global holding an instance by it too.
pub struct Comparison {
    pub only_here: Vec<String>,
    pub only_there: Vec<String>,
    pub other_calls: Vec<(String, String, Vec<String>)>,
    pub world: Vec<(String, i64)>,
    pub globals: Vec<(String, Option<String>, Option<String>)>,
    pub instances: Vec<Instances>,
}

/// A family's instances compared: how many live in each, how many of
/// those paired have another number there, the ones in one only (`R[i]`
/// with its fields).
#[derive(Debug)]
pub struct Instances {
    pub root: String,
    pub here: usize,
    pub there: usize,
    pub renumbered: usize,
    pub only_here: Vec<String>,
    pub only_there: Vec<String>,
}

/// Each struct of scripts built as JassHelper builds (JassHelper's,
/// wc3-build's) with the root of its family: the free list (`si__R_V`)
/// its `s__S_deallocate` reads or sets.
pub fn families(texts: &[&str]) -> Families {
    let o = Options { all: false, inline: false, nulls: false };
    let mut out = HashMap::new();
    let mut members = HashSet::new();
    for t in texts {
        members.extend(array_members(t));
        let Ok(fs) = functions_as(t, o, jass_rs::lexer::Dialect::Strict) else { continue };
        for f in fs {
            let Some(st) = f.name.strip_prefix("s__").and_then(|n| n.strip_suffix("_deallocate")) else { continue };
            if let Some(root) = f.reads.iter().chain(&f.sets).find_map(|g| g.strip_prefix("si__").and_then(|g| g.strip_suffix("_V"))) {
                out.insert(st.to_string(), root.to_string());
            }
        }
    }
    Families { roots: out, array_members: members }
}

/// The structs of scripts built as JassHelper builds: each one's family's
/// root, and the arrays of their array members (`s__S_f[this * k + i]`),
/// which aren't an instance's own field by its number.
#[derive(Default)]
pub struct Families {
    pub roots: HashMap<String, String>,
    pub array_members: HashSet<String>,
}

/// The globals `s__...` a script indexes as an array member's
/// (`s__S_f[x * k + ...]`, `k` a number).
fn array_members(text: &str) -> HashSet<String> {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut out = HashSet::new();
    let mut at = 0;
    while let Some(p) = text[at..].find('[') {
        let open = at + p;
        at = open + 1;
        let mut s = open;
        while s > 0 && word(b[s - 1]) {
            s -= 1;
        }
        let name = &text[s..open];
        if !name.starts_with("s__") {
            continue;
        }
        // `x * k +`
        let rest = text[open + 1..].trim_start();
        let n = rest.bytes().take_while(|c| word(*c)).count();
        let Some(rest) = rest[n..].trim_start().strip_prefix('*').map(str::trim_start) else { continue };
        let d = rest.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && d > 0 && rest[d..].trim_start().starts_with('+') {
            out.insert(name.to_string());
        }
    }
    out
}

/// The pairs of `a` and `b` alike in their order (Myers' diff); past its
/// room, each value's `k`-th in `a` with its `k`-th in `b`.
pub(crate) fn align<T: PartialEq + std::hash::Hash + Eq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len() as i64, b.len() as i64);
    let max = n + m;
    let w = (2 * max + 3) as usize;
    let mut v = vec![0i64; w];
    let mut trace: Vec<Vec<i64>> = Vec::new();
    let at = |k: i64| (k + max + 1) as usize;
    let mut end = None;
    'search: for d in 0..=max {
        if (d as usize + 1) * w > 40_000_000 {
            break;
        }
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                end = Some(d);
                break 'search;
            }
            k += 2;
        }
    }
    let Some(dd) = end else {
        let mut seen: HashMap<&T, Vec<usize>> = HashMap::new();
        for (j, x) in b.iter().enumerate().rev() {
            seen.entry(x).or_default().push(j);
        }
        return a.iter().enumerate().filter_map(|(i, x)| seen.get_mut(x).and_then(Vec::pop).map(|j| (i, j))).collect();
    };
    let (mut x, mut y) = (n, m);
    let mut pairs = Vec::new();
    for d in (0..=dd).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let pk = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) { k + 1 } else { k - 1 };
        let px = v[at(pk)];
        let py = px - pk;
        while x > px && y > py {
            pairs.push(((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            x = px;
            y = py;
        }
    }
    pairs.reverse();
    pairs
}

/// A global's name and index: `a[3]` → (`a`, 3).
fn element(k: &str) -> Option<(&str, i64)> {
    let (b, rest) = k.split_once('[')?;
    Some((b, rest.strip_suffix(']')?.parse().ok()?))
}

/// The instance pairing of [`compare`]: `there`'s globals given back as
/// here's (an instance's fields under its paired number, an instance held
/// as its paired one; those of instances in one only left out), and each
/// family compared.
fn pair_instances(here: &BTreeMap<String, String>, there: &BTreeMap<String, String>, fam: &Families) -> (BTreeMap<String, String>, HashSet<String>, Vec<Instances>) {
    let families = &fam.roots;
    let mut roots: Vec<&String> = families.values().collect::<HashSet<_>>().into_iter().collect();
    roots.sort();
    let count = |g: &BTreeMap<String, String>, r: &str| g.get(&format!("si__{r}_I")).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    let live = |g: &BTreeMap<String, String>, r: &str| -> Vec<i64> { (1..=count(g, r)).filter(|i| g.get(&format!("si__{r}_V[{i}]")).is_some_and(|v| v == "-1")).collect() };
    // Each family's fields: `s__S_f`, the longest struct `S` its name
    // starts with; an instance's own (no index past the instances made:
    // not an array member's).
    let mut fields: HashMap<String, String> = HashMap::new();
    let mut top: HashMap<String, i64> = HashMap::new();
    for k in here.keys().chain(there.keys()) {
        let Some((b, i)) = element(k) else { continue };
        let Some(rest) = b.strip_prefix("s__").filter(|_| !fam.array_members.contains(b)) else { continue };
        let st = families.keys().filter(|st| rest.len() > st.len() + 1 && rest.starts_with(st.as_str()) && rest.as_bytes()[st.len()] == b'_').max_by_key(|st| st.len());
        if let Some(st) = st {
            fields.insert(b.to_string(), families[st].clone());
            let t = top.entry(b.to_string()).or_default();
            *t = (*t).max(i);
        }
    }
    fields.retain(|f, r| top[f] <= count(here, r).max(count(there, r)));
    let mut of: HashMap<&str, Vec<&str>> = HashMap::new();
    for (f, r) in &fields {
        of.entry(r.as_str()).or_default().push(f.as_str());
    }
    for l in of.values_mut() {
        l.sort();
    }
    let (lh, lt): (HashMap<&str, Vec<i64>>, HashMap<&str, Vec<i64>>) = (roots.iter().map(|r| (r.as_str(), live(here, r))).collect(), roots.iter().map(|r| (r.as_str(), live(there, r))).collect());
    // A base (a global, an array) holding instances of a family: there's
    // values said as here's by the family's pairing.
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut maps: HashMap<String, HashMap<i64, i64>> = HashMap::new();
    let said = |refs: &HashMap<String, String>, maps: &HashMap<String, HashMap<i64, i64>>, base: &str, v: &str| -> String {
        match (refs.get(base).and_then(|r| maps.get(r)), v.parse::<i64>()) {
            (Some(m), Ok(n)) => m.get(&n).map_or_else(|| v.to_string(), |x| x.to_string()),
            _ => v.to_string(),
        }
    };
    // The first round by what isn't a number (an integer may be an
    // instance), the next by all, there's instances said as here's.
    for round in 0..6 {
        let loose = round == 0;
        let mut next: HashMap<String, HashMap<i64, i64>> = HashMap::new();
        for r in &roots {
            let fl = of.get(r.as_str()).cloned().unwrap_or_default();
            // Its fields (not its type: builds number types otherwise).
            let record = |g: &BTreeMap<String, String>, i: i64, theirs: bool, loose: bool| -> String {
                let mut s = String::new();
                for f in &fl {
                    s.push('|');
                    if let Some(v) = g.get(&format!("{f}[{i}]")) {
                        if loose && v.parse::<i64>().is_ok() {
                            s.push('#');
                        } else {
                            s.push_str(&if theirs { said(&refs, &maps, f, v) } else { v.clone() });
                        }
                    }
                }
                s
            };
            let (ih, it) = (&lh[r.as_str()], &lt[r.as_str()]);
            let a: Vec<String> = ih.iter().map(|&i| record(here, i, false, loose)).collect();
            let b: Vec<String> = it.iter().map(|&i| record(there, i, true, loose)).collect();
            let mut pairs = align(&a, &b);
            // Those left between, by what isn't a number: paired with
            // other values (a counter's after one made in one only).
            if !loose {
                let (ph, pt): (HashSet<usize>, HashSet<usize>) = (pairs.iter().map(|p| p.0).collect(), pairs.iter().map(|p| p.1).collect());
                let (ra, rb): (Vec<usize>, Vec<usize>) = ((0..ih.len()).filter(|i| !ph.contains(i)).collect(), (0..it.len()).filter(|j| !pt.contains(j)).collect());
                let la: Vec<String> = ra.iter().map(|&i| record(here, ih[i], false, true)).collect();
                let lb: Vec<String> = rb.iter().map(|&j| record(there, it[j], true, true)).collect();
                pairs.extend(align(&la, &lb).into_iter().map(|(x, y)| (ra[x], rb[y])));
            }
            next.insert((*r).clone(), pairs.into_iter().map(|(i, j)| (it[j], ih[i])).collect());
        }
        // Which family each base's numbers are: the one whose pairing
        // says most of those that differ, more than half of them.
        let mut votes: HashMap<(&str, &str), usize> = HashMap::new();
        let mut differ: HashMap<&str, usize> = HashMap::new();
        for (k, v) in there {
            let base = element(k).map_or(k.as_str(), |e| e.0);
            if machinery(base) || v.parse::<i64>().is_err() {
                continue;
            }
            // Here's element: a field's under the instance's paired number.
            let hk = match (element(k), fields.get(base)) {
                (Some((b, j)), Some(r)) => match next.get(r).and_then(|m| m.get(&j)) {
                    Some(i) => format!("{b}[{i}]"),
                    None => continue,
                },
                _ => k.clone(),
            };
            let Some(u) = here.get(&hk) else { continue };
            if u == v {
                continue;
            }
            *differ.entry(base).or_default() += 1;
            let n: i64 = v.parse().unwrap();
            for r in &roots {
                if next[*r].get(&n).is_some_and(|x| x.to_string() == *u) {
                    *votes.entry((base, r.as_str())).or_default() += 1;
                }
            }
        }
        let mut nrefs: HashMap<String, String> = HashMap::new();
        for ((b, r), k) in &votes {
            if *k * 2 > differ[b] && nrefs.get(*b).is_none_or(|x| votes[&(*b, x.as_str())] < *k) {
                nrefs.insert(b.to_string(), r.to_string());
            }
        }
        let done = !loose && next == maps && nrefs == refs;
        maps = next;
        refs = nrefs;
        if done {
            break;
        }
    }
    // There's globals as here's.
    let mut out = BTreeMap::new();
    let mut gone: HashSet<String> = HashSet::new();
    for (k, v) in there {
        let base = element(k).map_or(k.as_str(), |e| e.0);
        let key = match (element(k), fields.get(base)) {
            (Some((b, j)), Some(r)) if lt[r.as_str()].contains(&j) => match maps[r].get(&j) {
                Some(i) => format!("{b}[{i}]"),
                None => continue,
            },
            _ => k.clone(),
        };
        out.insert(key, said(&refs, &maps, base, v));
    }
    let mut report = Vec::new();
    for r in &roots {
        let m = &maps[*r];
        let paired_here: HashSet<i64> = m.values().copied().collect();
        let fl = of.get(r.as_str()).cloned().unwrap_or_default();
        let show = |g: &BTreeMap<String, String>, i: i64| -> String {
            let f: Vec<String> = fl.iter().filter_map(|f| g.get(&format!("{f}[{i}]")).map(|v| format!("{}={v}", f.strip_prefix("s__").unwrap_or(f)))).collect();
            format!("{r}[{i}] {}", f.join(" "))
        };
        let only_here: Vec<String> = lh[r.as_str()].iter().filter(|i| !paired_here.contains(i)).map(|&i| show(here, i)).collect();
        let only_there: Vec<String> = lt[r.as_str()].iter().filter(|j| !m.contains_key(j)).map(|&j| show(there, j)).collect();
        for i in lh[r.as_str()].iter().filter(|i| !paired_here.contains(i)) {
            for f in &fl {
                gone.insert(format!("{f}[{i}]"));
            }
        }
        let renumbered = m.iter().filter(|(j, i)| j != i).count();
        if renumbered > 0 || !only_here.is_empty() || !only_there.is_empty() {
            report.push(Instances { root: (*r).clone(), here: lh[r.as_str()].len(), there: lt[r.as_str()].len(), renumbered, only_here, only_there });
        }
    }
    (out, gone, report)
}

pub fn compare(here: &State, there: &State, keep_machinery: bool, families: &Families) -> Comparison {
    let kept = |n: &str| keep_machinery || !machinery(n);
    let kept_object = |n: &str| keep_machinery || !machinery_object(n);
    // The numbers taken out: what's compared of an object's calls.
    let plain = |c: &[String]| -> String {
        c.iter()
            .map(|l| {
                let mut o = String::new();
                let mut rest = l.as_str();
                while let Some(p) = rest.find(" #") {
                    o.push_str(&rest[..p + 2]);
                    rest = rest[p + 2..].trim_start_matches(|c: char| c.is_ascii_digit());
                }
                o.push_str(rest);
                o
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let group = |s: &State| -> BTreeMap<String, Vec<String>> {
        let mut g: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for n in s.objects.keys().filter(|n| kept_object(n)) {
            g.entry(base_name(n).to_string()).or_default().push(n.clone());
        }
        g
    };
    let (ga, gb) = (group(here), group(there));
    // There's object → here's.
    let mut pair: HashMap<String, String> = HashMap::new();
    let mut only_here = Vec::new();
    let mut only_there = Vec::new();
    let mut other_calls = Vec::new();
    let empty = Vec::new();
    for base in ga.keys().chain(gb.keys().filter(|k| !ga.contains_key(*k))) {
        let (la, lb) = (ga.get(base).unwrap_or(&empty), gb.get(base).unwrap_or(&empty));
        let mut left: Vec<&String> = lb.iter().collect();
        let mut unpaired = Vec::new();
        for n in la {
            let p = plain(&here.objects[n]);
            match left.iter().position(|m| plain(&there.objects[*m]) == p) {
                Some(k) => {
                    pair.insert(left.remove(k).clone(), n.clone());
                }
                None => unpaired.push(n),
            }
        }
        // The rest by their order: other calls, else in one only.
        for (k, n) in unpaired.iter().enumerate() {
            match left.get(k) {
                Some(m) => {
                    pair.insert((*m).clone(), (*n).clone());
                    let diff = line_diff(&here.objects[*n].join("\n"), &there.objects[*m].join("\n")).into_iter().filter(|l| !l.starts_with(' ')).collect();
                    other_calls.push(((*n).clone(), (*m).clone(), diff));
                }
                None => only_here.push((*n).clone()),
            }
        }
        only_there.extend(left.iter().skip(unpaired.len()).map(|m| (*m).clone()));
    }
    let (wa, wb) = (count(&here.world), count(&there.world));
    let mut world: Vec<(String, i64)> = Vec::new();
    for (c, n) in &wa {
        let d = n - wb.get(c).copied().unwrap_or(0);
        if d != 0 {
            world.push((c.to_string(), d));
        }
    }
    for (c, n) in &wb {
        if !wa.contains_key(c) {
            world.push((c.to_string(), -n));
        }
    }
    world.sort();
    // There's values naming its objects as here's paired with them.
    let theirs: BTreeMap<String, String> = there.globals.iter().map(|(k, v)| (k.clone(), pair.get(v).cloned().unwrap_or_else(|| v.clone()))).collect();
    // Struct instances paired: there's said as here's.
    let (theirs, gone, instances) = pair_instances(&here.globals, &theirs, families);
    let keys: std::collections::BTreeSet<&String> = here.globals.keys().chain(theirs.keys()).filter(|k| kept(k) && !gone.contains(*k)).collect();
    let globals = keys.into_iter().filter(|k| here.globals.get(*k) != theirs.get(*k)).map(|k| (k.clone(), here.globals.get(k).cloned(), theirs.get(k).cloned())).collect();
    Comparison { only_here, only_there, other_calls, world, globals, instances }
}

fn count(l: &[String]) -> HashMap<&str, i64> {
    let mut m: HashMap<&str, i64> = HashMap::new();
    for c in l {
        *m.entry(c.as_str()).or_default() += 1;
    }
    m
}


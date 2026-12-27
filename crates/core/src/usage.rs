//! How much of an AI plan is used up, read from what the tools leave on this PC.
//!
//! Which readings are the same account, how accounts of one provider add up to a pool, and what counts as an even pace follow
//! `packages/shared/src/usageLimits.ts` of T4 Code, which has it from T3 Code (MIT, © 2026 T3 Tools Inc.).
use crate::config::{Ai, Number, Seat};
use crate::date::{Date, DAY};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const HOUR: i64 = 3600;
const CLAUDE: &str = "claudeAgent";
const CODEX: &str = "codex";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Session,
    Weekly,
    Monthly,
    #[default]
    Other,
}
impl Kind {
    fn of(length: i64) -> Kind {
        match length {
            ..=0 => Kind::Other,
            l if l >= 28 * DAY => Kind::Monthly,
            l if l >= 7 * DAY => Kind::Weekly,
            _ => Kind::Session,
        }
    }
}

/// One limit of an account.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    /// Stays the same from one reading to the next, so that a partial one can be put into a full one.
    pub id: String,
    pub kind: Kind,
    /// What is limited, when it is not simply everything: a model, a feature.
    pub label: String,
    /// Per cent.
    pub used: f32,
    /// Unix seconds; 0 when nobody said.
    pub resets_at: i64,
    pub length: i64,
    /// Only for some models or providers.
    pub scoped: bool,
}

/// One account somewhere, or one reading of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    /// Tells accounts apart; given by `merge`.
    pub key: String,
    /// What it is called where it was read: the instance of a provider.
    pub id: String,
    pub driver: String,
    pub name: String,
    pub email: Option<String>,
    pub workspace: Option<String>,
    /// Stands for the sign-in where there is no address.
    pub credential: Option<String>,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    /// When the numbers were written, Unix seconds.
    pub seen: i64,
    /// How often a limit can still be reset by hand, if that is known.
    pub spare: Option<u32>,
    /// Read from what a tool leaves on this PC: it names no account, and limits it does not mention are as they were.
    pub partial: bool,
}

/// How spending compares with the time that has gone by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Ahead,
    On,
    Under,
}

/// A limit across all accounts of a provider.
#[derive(Clone, Debug, PartialEq)]
pub struct PoolWindow {
    pub id: String,
    pub kind: Kind,
    pub label: String,
    /// Per cent.
    pub used: f32,
    /// How much of the time has gone by, 0–1.
    pub gone: Option<f32>,
    pub pace: Option<Pace>,
    /// When parts of it come back, and how many per cent of the pool.
    pub resets: Vec<(i64, f32)>,
    pub scoped: bool,
}

/// All accounts of one provider.
#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    /// The name in the settings.
    pub id: String,
    pub name: String,
    pub accounts: Vec<Account>,
    pub windows: Vec<PoolWindow>,
    /// The oldest of the readings.
    pub seen: i64,
    pub spare: u32,
}

/// Something worth telling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    NearlyOut,
    Fresh,
}
const NEARLY: f32 = 90.0;

/// What happened between two readings of the same limit, in per cent.
pub fn turn(was: f32, is: f32) -> Option<Turn> {
    match (was >= NEARLY, is >= NEARLY) {
        (false, true) => Some(Turn::NearlyOut),
        (true, false) if is < was / 2.0 => Some(Turn::Fresh),
        _ => None,
    }
}

fn clamp(used: f64) -> f32 {
    if used.is_finite() {
        used.clamp(0.0, 100.0) as f32
    } else {
        0.0
    }
}

impl Window {
    /// The window as of `now`: after its reset nothing is used. Nobody may have asked the provider since.
    pub fn current(&self, now: i64) -> Window {
        let over = self.resets_at > 0 && now >= self.resets_at;
        Window { used: if over { 0.0 } else { self.used }, ..self.clone() }
    }
    /// How much of its time has gone by, 0–1.
    pub fn gone(&self, now: i64) -> Option<f32> {
        let left = self.resets_at - now;
        (self.length > 0 && left > 0).then(|| (1.0 - left as f32 / self.length as f32).clamp(0.0, 1.0))
    }
}
/// Five per cent to either side still are an even pace.
fn pace(used: f32, gone: f32) -> Pace {
    match used - gone * 100.0 {
        gap if gap > 5.0 => Pace::Ahead,
        gap if gap < -5.0 => Pace::Under,
        _ => Pace::On,
    }
}

/// What a provider is called when the account has no name.
fn provider(driver: &str) -> String {
    match driver {
        CLAUDE => "Claude".into(),
        "opencode" => "OpenCode".into(),
        "copilot" => "GitHub Copilot".into(),
        "muse" => "Muse Code".into(),
        // An account of one's own, `where#name`.
        d => crate::i18n::capital(d.rsplit('#').next().unwrap_or(d)),
    }
}

// The same account in more than one place.

impl Account {
    fn identity(&self) -> Option<String> {
        let email = self.email.as_ref().map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty());
        match email {
            Some(e) => Some(format!("{}:{e}", self.driver)),
            None => Some(format!("{}:credential:{}", self.driver, self.credential.as_ref()?)),
        }
    }
}
/// One address can stand for several workspaces, each with limits of its own. A reading that does not say which belongs to the only
/// one, or to none.
fn keys(all: &[Account]) -> Vec<Option<String>> {
    let mut places: HashMap<String, HashSet<&str>> = HashMap::new();
    for a in all {
        if let (Some(k), Some(w)) = (a.identity(), &a.workspace) {
            places.entry(k).or_default().insert(w);
        }
    }
    let key = |a: &Account| {
        let k = a.identity()?;
        match (&a.workspace, places.get(&k)) {
            (Some(w), _) => Some(format!("{k}:{w}")),
            (None, None) => Some(k),
            (None, Some(p)) => (p.len() == 1).then(|| format!("{k}:{}", p.iter().next().unwrap())),
        }
    };
    all.iter().map(key).collect()
}

/// Put readings of the same account together, in the order of first sight. The newest numbers count.
pub fn merge(all: Vec<Account>) -> Vec<Account> {
    let keys = keys(&all);
    let mut groups: Vec<(String, Vec<Account>)> = vec![];
    let (here, known): (Vec<_>, Vec<_>) = all.into_iter().zip(keys).partition(|(a, _)| a.partial);
    for (a, key) in known {
        let key = key.unwrap_or_else(|| format!("{}@{}", a.driver, a.id));
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(a),
            None => groups.push((key, vec![a])),
        }
    }
    for (a, _) in here {
        // The tool itself is signed in to the account that has no special name elsewhere.
        let same = |g: &&mut (String, Vec<Account>)| g.1.iter().any(|x| (&x.driver, &x.id) == (&a.driver, &a.id));
        match groups.iter_mut().filter(same).max_by_key(|g| g.1.iter().map(|x| x.seen).max()) {
            Some(g) => g.1.push(a),
            None => groups.push((format!("{}@{}", a.driver, a.id), vec![a])),
        }
    }
    groups.into_iter().filter_map(|(key, readings)| Some(Account { key, ..together(readings)? })).collect()
}
fn together(mut readings: Vec<Account>) -> Option<Account> {
    readings.sort_by_key(|r| r.seen);
    // A name somebody chose says more than that of the provider.
    let own = readings.iter().find(|r| !r.name.is_empty() && !r.name.eq_ignore_ascii_case(&provider(&r.driver))).map(|r| r.name.clone());
    let partial = readings.iter().all(|r| r.partial);
    let mut out = readings.into_iter().reduce(|old, mut new| {
        let mut windows = if new.partial { old.windows.clone() } else { vec![] };
        for mut w in std::mem::take(&mut new.windows) {
            if let Some(before) = old.windows.iter().find(|x| x.id == w.id) {
                // When a limit starts over is as true as before if only an older reading says it.
                if w.resets_at == 0 && before.resets_at > new.seen {
                    w.resets_at = before.resets_at;
                }
                if w.length == 0 {
                    w.length = before.length;
                }
            }
            match windows.iter_mut().find(|x| x.id == w.id) {
                Some(x) => *x = w,
                None => windows.push(w),
            }
        }
        let (seen, plan, spare) = (new.seen, new.plan.clone().or_else(|| old.plan.clone()), new.spare.or(old.spare));
        // Who it is says whoever knows the account.
        Account { windows, seen, plan, spare, ..if new.partial { old } else { new } }
    })?;
    out.partial = partial;
    if let Some(n) = own {
        out.name = n;
    }
    Some(out)
}

// Accounts of one provider.

/// How much a plan allows, compared with the smallest one.
fn capacity(a: &Account, kind: Kind) -> Option<f32> {
    let plan = a.plan.as_deref()?;
    match (a.driver.as_str(), kind) {
        (CODEX, Kind::Session | Kind::Weekly) => match plan {
            "ChatGPT Plus Subscription" => Some(1.0),
            "ChatGPT Pro 100 Subscription" => Some(5.0),
            "ChatGPT Pro 200 Subscription" => Some(20.0),
            _ => None,
        },
        // What Claude says about its plans is about the session only.
        (CLAUDE, Kind::Session) => match plan.trim_start_matches("Claude ").trim_end_matches(" Subscription") {
            "Pro" => Some(1.0),
            "Max" => Some(5.0),
            "Ultra" => Some(20.0),
            _ => None,
        },
        _ => None,
    }
}
struct Member<'a> {
    account: &'a Account,
    window: Window,
    /// Per cent that the reset brings back.
    refill: f32,
}
/// With nothing left for the week, what the session has left is of no use.
fn member<'a>(a: &'a Account, w: &Window, now: i64) -> Member<'a> {
    let window = w.current(now);
    let whole = |x: &Window| if a.driver == CLAUDE { x.id == "seven_day" } else { a.driver == CODEX && x.kind == Kind::Weekly };
    let week = a.windows.iter().map(|x| x.current(now)).find(|x| window.kind == Kind::Session && x.used >= 100.0 && whole(x));
    let Some(week) = week else { return Member { account: a, refill: window.used, window } };
    let after = now.max(a.seen);
    let (resets_at, refill) = match (window.resets_at, week.resets_at) {
        // Without both clocks nobody knows when it can be used again.
        (s, w) if s <= after || w <= after => (0, 0.0),
        (s, w) if s <= w => (w, 100.0),
        (s, _) if window.used >= 100.0 => (s, 100.0),
        (_, w) => (w, 100.0 - window.used),
    };
    // Nobody spent that in the session, so there is no pace either.
    Member { account: a, refill, window: Window { used: 100.0, resets_at, length: 0, ..window } }
}
/// Codex names places, not limits; its credits are something else.
fn pool_key(driver: &str, w: &Window) -> String {
    if driver == CODEX && w.id != "individual" {
        format!("{:?}", w.kind)
    } else {
        format!("{:?}:{}", w.kind, w.id)
    }
}
/// Antigravity has limits for each family of models; those of one belong together.
fn rank(driver: &str, id: &str, kind: Kind) -> (u8, Kind) {
    let family = match id {
        _ if driver != "antigravity" => 0,
        i if i.starts_with("gemini-") => 0,
        i if i.starts_with("3p-") => 1,
        _ => 2,
    };
    (family, kind)
}

fn windows(accounts: &[Account], now: i64) -> Vec<PoolWindow> {
    let mut groups: Vec<(String, Vec<Member>)> = vec![];
    for a in accounts {
        for w in &a.windows {
            let mut key = pool_key(&a.driver, w);
            if groups.iter().any(|g| g.0 == key && g.1.iter().any(|m| std::ptr::eq(m.account, a))) {
                key = format!("{:?}:{}", w.kind, w.id);
            }
            let m = member(a, w, now);
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.1.push(m),
                None => groups.push((key, vec![m])),
            }
        }
    }
    let one = |(_, members): (String, Vec<Member>)| {
        let first = members[0].window.clone();
        // One unknown plan, and they cannot be compared: then each counts once.
        let known: Option<Vec<f32>> = members.iter().map(|m| capacity(m.account, first.kind)).collect();
        let weights = known.unwrap_or_else(|| vec![1.0; members.len()]);
        let total: f32 = weights.iter().sum();
        let all = || members.iter().zip(weights.iter().copied());
        let used = all().map(|(m, w)| m.window.used * w).sum::<f32>() / total;
        // Only limits with a clock have a pace.
        let timed: Vec<(f32, f32, f32)> = all().filter_map(|(m, w)| Some((m.window.used, m.window.gone(now)?, w))).collect();
        let sum: f32 = timed.iter().map(|t| t.2).sum();
        let gone = (!timed.is_empty()).then(|| timed.iter().map(|t| t.1 * t.2).sum::<f32>() / sum);
        let spent = timed.iter().map(|t| t.0 * t.2).sum::<f32>() / sum;
        let mut resets: Vec<_> = all().filter(|(m, _)| m.window.resets_at > 0).map(|(m, w)| (m.window.resets_at, (m.refill * w / total).round())).collect();
        resets.sort_by_key(|r| r.0);
        PoolWindow { id: first.id, kind: first.kind, label: first.label, used: used.clamp(0.0, 100.0), pace: gone.map(|g| pace(spent, g)), gone, resets, scoped: first.scoped }
    };
    let mut out: Vec<PoolWindow> = groups.into_iter().map(one).collect();
    let driver = accounts.first().map_or("", |a| a.driver.as_str());
    out.sort_by_key(|w| rank(driver, &w.id, w.kind));
    out
}

/// The accounts by provider: Claude and Codex first, the others as they come.
pub fn pools(accounts: &[Account], now: i64) -> Vec<Pool> {
    let mut drivers: Vec<&str> = vec![];
    for a in accounts {
        if !drivers.contains(&a.driver.as_str()) {
            drivers.push(&a.driver);
        }
    }
    drivers.sort_by_key(|d| match *d {
        CLAUDE => 0,
        CODEX => 1,
        _ => 2,
    });
    let pool = |d: &str| {
        let accounts: Vec<Account> = accounts.iter().filter(|a| a.driver == d).cloned().collect();
        let name = match &accounts[..] {
            [one] if !one.name.is_empty() => one.name.clone(),
            _ => provider(d),
        };
        Pool {
            id: if d == CLAUDE { "claude".into() } else { d.into() },
            name,
            windows: windows(&accounts, now),
            seen: accounts.iter().map(|a| a.seen).min().unwrap_or(0),
            spare: accounts.iter().filter_map(|a| a.spare).fold(0, u32::saturating_add),
            accounts,
        }
    };
    drivers.into_iter().map(pool).collect()
}

impl Pool {
    /// Whose service it is.
    pub fn maker(&self) -> String {
        match self.accounts.first() {
            // What somebody wrote down is nobody's service.
            Some(a) if a.driver.contains('#') => self.name.clone(),
            Some(a) => provider(&a.driver),
            None => String::new(),
        }
    }
    fn has(&self, id: &str) -> bool {
        self.windows.iter().any(|w| w.id == id)
    }
    /// What the panel lists: Cursor's total says nothing next to its two parts.
    pub fn listed(&self) -> impl Iterator<Item = &PoolWindow> {
        let parts = self.has("autoPercentUsed") && self.has("apiPercentUsed");
        self.windows.iter().filter(move |w| !(parts && w.id == "totalPercentUsed"))
    }
    /// The one number that stands for the whole plan.
    pub fn main(&self, which: Number) -> Option<&PoolWindow> {
        let rolling = ["five_hour", "seven_day", "primary", "secondary"].iter().any(|i| self.has(i));
        // Extra spending only starts where a plan with rolling limits ends, and a single model is not everything.
        let extra = |w: &PoolWindow| rolling && matches!(w.id.as_str(), "monthly_spend" | "individual");
        let mut from: Vec<&PoolWindow> = self.windows.iter().filter(|w| !w.scoped && !extra(w)).collect();
        if let Some(total) = from.iter().copied().find(|w| w.id == "totalPercentUsed") {
            from = vec![total];
        }
        if from.is_empty() {
            from = self.windows.iter().collect();
        }
        let want = match which {
            Number::Fullest => None,
            Number::Session => Some(Kind::Session),
            Number::Week => Some(Kind::Weekly),
        };
        if from.iter().any(|w| Some(w.kind) == want) {
            from.retain(|w| Some(w.kind) == want);
        }
        from.into_iter().max_by(|a, b| a.used.total_cmp(&b.used))
    }
}

/// Where each provider is shown. Unless told otherwise, the first three are on the bar.
pub fn seats(cfg: &Ai, pools: &[Pool]) -> Vec<Seat> {
    let usual = |i| if i < 3 { Seat::Bar } else { Seat::Panel };
    pools.iter().enumerate().map(|(i, p)| cfg.accounts.get(&p.id).copied().unwrap_or(usual(i))).collect()
}

fn num(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| v.get(k)).and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse().ok()))
}
/// Whole seconds, within reason: what is read may be anything.
fn secs(n: f64) -> i64 {
    n.clamp(0.0, 1e11) as i64
}
fn length(minutes: Option<f64>) -> i64 {
    secs(minutes.unwrap_or(0.0) * 60.0)
}
/// A moment as Unix seconds, or written out: `2026-12-26T17:50:51.000Z`.
fn moment(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() {
        // Some count in thousandths.
        return Some(secs(if n > 1e11 { n / 1000.0 } else { n }));
    }
    let s = v.as_str()?;
    let day = Date::parse(s.get(..10)?)?;
    let part = |r: std::ops::Range<usize>| s.get(r).and_then(|x| x.parse::<i64>().ok());
    let mut t = day.days() * DAY;
    if s.len() > 10 {
        t += part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19).unwrap_or(0);
    }
    // `+02:00` at the end.
    let zone = s.len().checked_sub(6).and_then(|i| s.get(i..)).filter(|z| s.len() > 19 && z.starts_with(['+', '-']) && z.as_bytes()[3] == b':');
    if let Some(z) = zone {
        let away = z.get(1..3)?.parse::<i64>().ok()? * 3600 + z.get(4..6)?.parse::<i64>().ok()? * 60;
        t -= if z.starts_with('-') { -away } else { away };
    }
    Some(t)
}

/// Session files arrive in descending modification order. A later write can be
/// unrelated to limits, so compare the readings themselves until no newer one can fit.
pub fn newest_codex<T>(files: &[(i64, T)], signed_in: Option<i64>, read: impl Fn(&T) -> Option<Vec<u8>>) -> Option<Account> {
    let mut best: Option<Account> = None;
    for (at, file) in files {
        if signed_in.is_some_and(|t| *at <= t) || best.as_ref().is_some_and(|p| p.seen >= *at) {
            break;
        }
        let Some(bytes) = read(file) else { continue };
        // File timestamps alone cannot establish which side of a sign-in a reading belongs to.
        let fallback = if signed_in.is_some() { 0 } else { *at };
        let Some(plan) = codex(&String::from_utf8_lossy(&bytes), fallback) else { continue };
        if signed_in.is_some_and(|t| plan.seen <= t) {
            continue;
        }
        if best.as_ref().is_none_or(|p| p.seen < plan.seen) {
            best = Some(plan);
        }
    }
    best
}

/// A limit as every plan of that provider has it, by the name T4 Code gives it.
fn standard(id: &str, used: f64, resets_at: i64, length: i64) -> Window {
    Window { id: id.into(), kind: Kind::of(length), used: clamp(used), resets_at, length, ..Default::default() }
}
/// What a tool on this PC says about the account it is signed in to.
fn local(driver: &str, id: &str, windows: Vec<Window>, seen: i64) -> Option<Account> {
    (!windows.is_empty()).then(|| Account { id: id.into(), driver: driver.into(), name: provider(driver), windows, seen, partial: true, ..Default::default() })
}

/// What Claude Code passes to a status line command on stdin.
pub fn claude(json: &str, seen: i64) -> Option<Account> {
    let v: Value = serde_json::from_str(json).ok()?;
    let limits = v.get("rate_limits")?;
    let win = |k: &str, length: i64| {
        let w = limits.get(k)?;
        Some(standard(k, num(w, &["used_percentage"])?, secs(num(w, &["resets_at"])?), length))
    };
    local(CLAUDE, "claude", [win("five_hour", 5 * HOUR), win("seven_day", 7 * DAY)].into_iter().flatten().collect(), seen)
}

/// The history the Claude app keeps of the limits of the plan. It does not say when they start over, so a limit counts as over once all
/// of its time has gone by since.
pub fn claude_app(json: &str, now: i64) -> Option<Account> {
    let v: Value = serde_json::from_str(json).ok()?;
    let (seen, last) = v.get("samples")?.as_array()?.iter().filter_map(|s| Some((secs(num(s, &["t"])? / 1000.0), s.get("u")?))).max_by_key(|s| s.0)?;
    let win = |k: &str, id: &str, length: i64| {
        let used = num(last, &[k])?;
        Some(standard(id, if now - seen >= length { 0.0 } else { used }, 0, length))
    };
    local(CLAUDE, "claude", [win("fh", "five_hour", 5 * HOUR), win("sd", "seven_day", 7 * DAY)].into_iter().flatten().collect(), seen)
}

/// The last limits recorded in a Codex session file (one JSON object per line).
pub fn codex(jsonl: &str, seen: i64) -> Option<Account> {
    jsonl.lines().rev().filter(|l| l.contains("rate_limits")).find_map(|l| {
        let v: Value = serde_json::from_str(l).ok()?;
        if v.get("type").is_some_and(|t| t != "event_msg") || v.pointer("/payload/type").is_some_and(|t| t != "token_count") {
            return None;
        }
        let limits = v.pointer("/payload/rate_limits").or_else(|| v.get("rate_limits"))?;
        // Extra limits (for example, a single model) can follow the plan in the same session.
        if limits.get("limit_id").and_then(Value::as_str).is_some_and(|id| !id.is_empty() && id != CODEX) {
            return None;
        }
        // Later writes to the session do not make this reading newer.
        let seen = v.get("timestamp").and_then(moment).unwrap_or(seen);
        // The two are places. Without a length, the first is a session, or a month on the small plans.
        let small = matches!(limits.get("plan_type").and_then(Value::as_str), Some("free" | "go"));
        let mut windows = vec![];
        for (k, usual) in [("primary", if small { 30 * DAY } else { 5 * HOUR }), ("secondary", 7 * DAY)] {
            let Some(w) = limits.get(k).filter(|w| w.is_object()) else { continue };
            let long = num(w, &["window_minutes"]).map_or(usual, |m| length(Some(m)));
            let resets_at = num(w, &["resets_at", "resetsAt", "reset_at"]).map(secs).or_else(|| num(w, &["resets_in_seconds"]).map(|t| seen + secs(t))).unwrap_or(0);
            windows.push(standard(k, num(w, &["used_percent", "usedPercent"])?, resets_at, long));
        }
        local(CODEX, CODEX, windows, seen)
    })
}

/// A limit as T3 Code and T4 Code write it down.
fn reported(w: &Value) -> Option<Window> {
    let text = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or_default();
    let (label, length) = (text("label"), length(num(w, &["windowDurationMins"])));
    let kind = match (text("kind"), label) {
        ("session", _) | ("", "Session") => Kind::Session,
        ("weekly", _) | ("", "Weekly") => Kind::Weekly,
        ("monthly", _) | ("", "Monthly") => Kind::Monthly,
        ("", _) => Kind::of(length),
        _ => Kind::Other,
    };
    let id = [text("id"), label, text("kind")].into_iter().find(|t| !t.is_empty()).unwrap_or("limit");
    Some(Window {
        id: id.into(),
        kind,
        // Those have a name in every language.
        label: if ["Session", "Weekly", "Monthly", "Overall"].contains(&label) { String::new() } else { label.into() },
        used: clamp(num(w, &["usedPercent"])?),
        resets_at: w.get("resetsAt").and_then(moment).unwrap_or(0),
        length,
        scoped: id.starts_with("seven_day_") || w.get("modelIds").is_some() || w.get("providerIds").is_some(),
    })
}

/// One of the files in which T3 Code and T4 Code keep what they know about a provider.
pub fn t3(json: &str) -> Option<Account> {
    let v: Value = serde_json::from_str(json).ok()?;
    let at = |p: &str| v.pointer(p).and_then(Value::as_str).filter(|t| !t.is_empty());
    let off = |k: &str| v.get(k).and_then(Value::as_bool) == Some(false);
    if off("enabled") || off("installed") || at("/availability") == Some("unavailable") {
        return None;
    }
    let limits = v.get("usageLimits")?;
    if limits.get("needsUsageAccess").is_some() || limits.get("unavailable").is_some() {
        return None;
    }
    let windows: Vec<_> = limits.get("windows")?.as_array()?.iter().filter_map(reported).collect();
    let driver = at("/driver").or(at("/instanceId"))?;
    let id = match at("/instanceId").unwrap_or(driver) {
        CLAUDE => "claude",
        i => i,
    };
    let own = |p: &str| at(p).map(String::from);
    (!windows.is_empty()).then(|| Account {
        id: id.into(),
        driver: driver.into(),
        name: own("/displayName").unwrap_or_else(|| provider(driver)),
        email: own("/auth/email"),
        workspace: own("/auth/workspaceId"),
        credential: own("/usageLimits/credentialFingerprint"),
        plan: own("/auth/label"),
        windows,
        seen: limits.get("checkedAt").and_then(moment).unwrap_or(0),
        spare: limits.pointer("/resetCredits/availableCount").and_then(Value::as_u64).map(|n| n.min(u32::MAX as u64) as u32),
        ..Default::default()
    })
}

/// Numbers somebody writes down for us: one account, a list of them, or `{"accounts": […]}`. An account is what an HTTP quota source of
/// T4 Code answers, `{"id": "…", "label": "…", "windows": [{"id": "…", "kind": "monthly", "label": "…", "usedPercent": 42, "resetsAt": "…"}]}`,
/// or shorter `{"name": "…", "windows": [{"label": "…", "used": 42, "of": 100, "resets_at": …, "minutes": 10080}]}`.
pub fn own(json: &str, from: &str, seen: i64) -> Vec<Account> {
    if let Some(p) = t3(json) {
        return vec![p];
    }
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let list = match v.get("accounts").unwrap_or(&v) {
        Value::Array(a) => a.clone(),
        one => vec![one.clone()],
    };
    let account = |v: &Value| {
        let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|t| !t.is_empty());
        let name = text("name").or(text("label"))?;
        let one = |(n, w): (usize, &Value)| {
            if w.get("usedPercent").is_some() {
                return reported(w);
            }
            let of = num(w, &["of"]).filter(|o| *o > 0.0).unwrap_or(100.0);
            let resets_at = w.get("resets_at").and_then(moment).unwrap_or(0);
            let label = w.get("label").and_then(Value::as_str).unwrap_or_default();
            Some(Window { label: label.into(), ..standard(&n.to_string(), num(w, &["used"])? / of * 100.0, resets_at, length(num(w, &["minutes"]))) })
        };
        let windows: Vec<_> = v.get("windows")?.as_array()?.iter().enumerate().filter_map(one).collect();
        // Each is a provider of its own: what two budgets have in common, nobody knows.
        let id = format!("{from}#{}", text("id").unwrap_or(name));
        let seen = v.get("seen").and_then(moment).unwrap_or(seen);
        (!windows.is_empty()).then(|| Account { driver: id.clone(), id, name: name.into(), windows, seen, ..Default::default() })
    };
    list.iter().filter_map(account).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const SESSION: i64 = 5 * HOUR;
    const WEEK: i64 = 7 * DAY;
    fn win(id: &str, used: f32, resets_at: i64, length: i64) -> Window {
        Window { id: id.into(), kind: Kind::of(length), used, resets_at, length, ..Default::default() }
    }
    fn account(driver: &str, email: &str, plan: &str, windows: Vec<Window>) -> Account {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Account { driver: driver.into(), id: driver.into(), email: some(email), plan: some(plan), windows, ..Default::default() }
    }
    fn pool(driver: &str, windows: Vec<Window>, now: i64) -> Pool {
        pools(&[account(driver, "", "", windows)], now).remove(0)
    }
    fn used(p: &Pool) -> Vec<(&str, f32)> {
        p.windows.iter().map(|w| (w.id.as_str(), w.used)).collect()
    }

    #[test]
    fn reads_claude() {
        let p = claude(r#"{"model":{},"rate_limits":{"five_hour":{"used_percentage":34,"resets_at":1000},"seven_day":{"used_percentage":58.5,"resets_at":2000}}}"#, 5).unwrap();
        assert_eq!(p.windows, [win("five_hour", 34.0, 1000, SESSION), win("seven_day", 58.5, 2000, WEEK)]);
        assert_eq!(claude(r#"{"rate_limits":{}}"#, 0), None);
        assert_eq!(claude("nope", 0), None);
    }
    const APP: &str = r#"{"version":2,"samples":[{"t":100000000,"org":"a","u":{"fh":9,"sd":28}},{"t":101000000,"org":"a","u":{"fh":12,"sd":28}},{"t":99000000,"u":{}}]}"#;
    #[test]
    fn reads_the_claude_app() {
        let used = |now| claude_app(APP, now).unwrap().windows.iter().map(|w| w.used).collect::<Vec<_>>();
        let p = claude_app(APP, 101_000).unwrap();
        assert_eq!((p.id.as_str(), p.seen), ("claude", 101_000));
        assert_eq!(p.windows, [win("five_hour", 12.0, 0, SESSION), win("seven_day", 28.0, 0, WEEK)]);
        assert_eq!((used(101_000 + 17_999), used(101_000 + 18_000), used(101_000 + 7 * DAY)), (vec![12.0, 28.0], vec![0.0, 28.0], vec![0.0, 0.0]));
        for bad in ["", "[]", "{}", r#"{"samples":[]}"#, r#"{"samples":[{"t":1,"u":{}}]}"#, r#"{"samples":[{"t":"x","u":{"fh":1}}]}"#] {
            assert_eq!(claude_app(bad, 0), None, "{bad}");
        }
    }
    #[test]
    fn a_partial_reading_goes_into_what_is_known() {
        let line = |resets: i64, seen| claude(&format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":5,"resets_at":{resets}}}}}}}"#), seen).unwrap();
        let app = || claude_app(APP, 101_000).unwrap();
        for all in [vec![line(110_000, 95_000), app()], vec![app(), line(110_000, 95_000)]] {
            let m = merge(all);
            assert_eq!((m.len(), &m[0].windows[..]), (1, &[win("five_hour", 12.0, 110_000, SESSION), win("seven_day", 28.0, 0, WEEK)][..]));
        }
        assert_eq!(merge(vec![line(100_500, 95_000), app()])[0].windows[0].resets_at, 0, "that one was over before");
        assert_eq!(merge(vec![app(), line(120_000, 102_000)])[0].windows, [win("five_hour", 5.0, 120_000, SESSION), win("seven_day", 28.0, 0, WEEK)]);
        // What the program with all accounts knows about this one stays, whoever is newer.
        let windows = vec![win("five_hour", 1.0, 120_000, SESSION), win("seven_day_opus", 70.0, 0, WEEK)];
        let full = Account { id: "claude".into(), name: "Work".into(), seen: 90_000, ..account(CLAUDE, "a@b.c", "Claude Pro Subscription", windows) };
        let m = merge(vec![line(120_000, 102_000), full.clone()]);
        assert_eq!((m.len(), m[0].key.as_str(), m[0].name.as_str(), m[0].seen), (1, "claudeAgent:a@b.c", "Work", 102_000));
        assert_eq!((m[0].windows.iter().map(|w| w.used).collect::<Vec<_>>(), m[0].plan.is_some()), (vec![5.0, 70.0], true));
        // A newer full one counts whole.
        assert_eq!(merge(vec![line(120_000, 80_000), full.clone()])[0].windows, full.windows);
    }
    #[test]
    fn reads_the_last_codex_line() {
        let f = "{\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":10.0,\"window_minutes\":300,\"resets_at\":50}}}}\n{\"x\":1}\n{\"payload\":{\"rate_limits\":{\"primary\":{\"used_percent\":46.0,\"window_minutes\":300,\"resets_at\":99},\"secondary\":{\"used_percent\":61.0,\"window_minutes\":10080,\"resets_in_seconds\":10}}}}\nbroken rate_limits";
        assert_eq!(codex(f, 100).unwrap().windows, [win("primary", 46.0, 99, SESSION), win("secondary", 61.0, 110, WEEK)]);
        let small = r#"{"payload":{"rate_limits":{"plan_type":"free","primary":{"used_percent":4}}}}"#;
        assert_eq!(codex(small, 0).unwrap().windows[0].kind, Kind::Monthly);
    }
    #[test]
    fn switching_accounts_waits_for_a_new_reading() {
        let line = r#"{"timestamp":90,"payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":99,"resets_at":700}}}}"#;
        let files = [(130, line), (119, line)];
        let read = |s: &&str| Some(s.as_bytes().to_vec());
        assert_eq!(newest_codex(&files, None, read).unwrap().seen, 90);
        assert_eq!(newest_codex(&files, Some(100), read), None);
        assert_eq!(newest_codex(&files, Some(90), read), None);
        let missing = line.replace(r#""timestamp":90,"#, "");
        assert_eq!(newest_codex(&[(130, missing.as_str())], Some(100), read), None);
        let fresh =
            r#"{"timestamp":115,"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":53,"resets_at":700},"secondary":{"used_percent":8,"resets_at":800}}}}"#;
        let plan = newest_codex(&[(130, line), (119, fresh)], Some(100), read).unwrap();
        assert_eq!(plan.seen, 115);
        let (ai, pool) = (Ai::default(), pools(&merge(vec![plan]), 120).remove(0));
        let left = |which| (ai.shown(pool.main(which).unwrap().used / 100.0) * 100.0).round() as i32;
        assert_eq!((left(Number::Session), left(Number::Week)), (47, 92));
    }
    #[test]
    fn unrelated_session_events_are_not_usage_readings() {
        let quoted = r#"{"type":"response_item","payload":{"rate_limits":{"primary":{"used_percent":1,"resets_at":900}}}}"#;
        assert_eq!(codex(quoted, 135), None);
    }
    #[test]
    fn a_separate_limit_is_not_the_codex_plan() {
        let plan = r#"{"payload":{"rate_limits":{"limit_id":"codex","primary":{"used_percent":46,"resets_at":600}}}}"#;
        let other = r#"{"payload":{"rate_limits":{"limit_id":"codex_other","primary":{"used_percent":98,"resets_at":700}}}}"#;
        assert_eq!(codex(&format!("{plan}\n{other}"), 100).unwrap().windows, [win("primary", 46.0, 600, SESSION)]);
        assert_eq!(codex(other, 100), None);
    }
    #[test]
    fn writing_to_a_session_does_not_refresh_its_limits() {
        let line = r#"{"timestamp":"1970-01-01T00:01:00.500Z","payload":{"rate_limits":{"primary":{"used_percent":80,"resets_in_seconds":30}}}}"#;
        let p = codex(line, 120).unwrap();
        assert_eq!(p.seen, 60);
        assert_eq!(p.windows, [win("primary", 80.0, 90, SESSION)]);
        let files = [(120, Some(line.to_string())), (100, None), (80, Some(line.replace("01:00", "01:15"))), (70, None)];
        let newest = newest_codex(&files, None, |file| Some(file.as_ref()?.as_bytes().to_vec())).unwrap();
        assert_eq!((newest.seen, newest.windows[0].resets_at), (75, 105));
    }
    const T3: &str = r#"{"displayName":"Work","driver":"cursor","instanceId":"cursor_work","enabled":true,"auth":{"email":"a@b.c","label":"Pro"},"usageLimits":{"checkedAt":"1970-01-02T00:00:10.500Z","windows":[
        {"id":"apiPercentUsed","kind":"monthly","label":"Other Models","usedPercent":100,"resetsAt":"1970-01-03T01:00:00.000Z","windowDurationMins":44640},
        {"id":"totalPercentUsed","kind":"monthly","label":"Overall","usedPercent":66.6,"resetsAt":"1970-01-03T01:00:00.000Z","windowDurationMins":44640}],"resetCredits":{"availableCount":2}}}"#;
    #[test]
    fn reads_t3_code() {
        let p = t3(T3).unwrap();
        assert_eq!((p.id.as_str(), p.name.as_str(), p.driver.as_str(), p.seen, p.spare), ("cursor_work", "Work", "cursor", DAY + 10, Some(2)));
        assert_eq!((p.email.as_deref(), p.plan.as_deref()), (Some("a@b.c"), Some("Pro")));
        assert_eq!(p.windows[1], win("totalPercentUsed", 66.6, 2 * DAY + HOUR, 44640 * 60));
        let pool = pools(&merge(vec![p]), 0).remove(0);
        assert_eq!(pool.main(Number::Fullest).unwrap().used, 66.6, "one model being used up is not the whole plan");
        assert_eq!((pool.name.as_str(), pool.maker().as_str(), pool.spare), ("Work", "Cursor", 2));
        assert_eq!(t3(r#"{"driver":"claudeAgent","instanceId":"claudeAgent","usageLimits":{"windows":[{"label":"Weekly","usedPercent":3}]}}"#).unwrap().id, "claude");
        let failed = T3.replace(r#""resetCredits""#, r#""unavailable":{"reason":"probeFailed"},"resetCredits""#);
        for bad in ["", "[]", "{}", r#"{"driver":"x","usageLimits":{"windows":[]}}"#, &T3.replace("true", "false"), &T3.replace(r#"enabled":true"#, r#"installed":false"#), &failed] {
            assert_eq!(t3(bad), None, "{bad}");
        }
    }
    #[test]
    fn reads_what_people_write() {
        let p = own(r#"[{"name":"Budget","windows":[{"label":"Tokens","used":5,"of":20,"resets_at":"1970-01-02","minutes":60}]},{"name":"empty","windows":[]},7]"#, "f", 9);
        assert_eq!((p.len(), p[0].id.as_str(), p[0].windows[0].used, p[0].windows[0].resets_at, p[0].seen), (1, "f#Budget", 25.0, DAY, 9));
        assert_eq!(own(r#"{"accounts":[{"name":"A","windows":[{"used":300}]}]}"#, "f", 0)[0].windows[0].used, 100.0);
        assert_eq!(own(T3, "f", 0)[0].id, "cursor_work");
        assert!(own("{", "f", 0).is_empty() && own("{}", "f", 0).is_empty());
        // The answer of an HTTP quota source, from the manual of T4 Code.
        let http = r#"{"version":1,"accounts":[
            {"id":"primary","label":"My coding plan","windows":[{"id":"monthly","kind":"monthly","label":"Monthly budget","usedPercent":35,"resetsAt":"1970-01-02T00:00:00Z"}]},
            {"id":"second","label":"Another","windows":[{"id":"monthly","kind":"monthly","label":"Monthly budget","usedPercent":5}]}]}"#;
        let all = pools(&merge(own(http, "u", 0)), 0);
        assert_eq!(all.iter().map(|p| (p.id.as_str(), p.name.as_str(), p.windows[0].used)).collect::<Vec<_>>(), [("u#primary", "My coding plan", 35.0), ("u#second", "Another", 5.0)]);
        assert_eq!((all[0].windows[0].kind, all[0].windows[0].label.as_str()), (Kind::Monthly, "Monthly budget"));
    }
    #[test]
    fn knows_moments() {
        let m = |s: &str| moment(&Value::String(s.into()));
        assert_eq!(m("1970-01-01T02:00:00+02:00"), Some(0));
        assert_eq!(m("1970-01-01T00:00:05.250Z"), Some(5));
        assert_eq!(moment(&serde_json::json!(1_700_000_000_000i64)), Some(1_700_000_000));
        assert_eq!((m("soon"), m("1970-01-01T"), m("ąęśćżźółnń")), (None, None, None));
    }
    #[test]
    fn an_address_and_a_workspace_make_an_account() {
        let a = |email: &str, place: &str, seen| Account { seen, workspace: (!place.is_empty()).then(|| place.into()), ..account(CODEX, email, "", vec![win("primary", 1.0, 0, WEEK)]) };
        let m = |v| merge(v).into_iter().map(|p| (p.key, p.seen)).collect::<Vec<_>>();
        assert_eq!(m(vec![a("A@b.c ", "", 1), a("x@y.z", "", 2), a("a@b.c", "", 3)]), [("codex:a@b.c".to_string(), 3), ("codex:x@y.z".to_string(), 2)]);
        assert_eq!(m(vec![a("a@b.c", "one", 1), a("a@b.c", "", 3)]), [("codex:a@b.c:one".to_string(), 3)], "the only workspace there is");
        assert_eq!(m(vec![a("a@b.c", "one", 1), a("a@b.c", "two", 2), a("a@b.c", "", 3)]).len(), 3, "nobody knows which");
        assert_eq!(m(vec![a("", "", 1), a("", "", 3)]), [("codex@codex".to_string(), 3)]);
    }
    #[test]
    fn accounts_count_by_what_their_plans_allow() {
        let two = |plan: &str| {
            let a = |email, plan: &str, used, days| account(CODEX, email, plan, vec![win("primary", used, days * DAY, WEEK)]);
            [a("a", "ChatGPT Plus Subscription", 100.0, 4), a("b", plan, 40.0, 2)]
        };
        let p = pools(&two("ChatGPT Pro 100 Subscription"), DAY).remove(0);
        assert_eq!((p.accounts.len(), p.name.as_str(), used(&p)), (2, "Codex", vec![("primary", 50.0)]));
        assert_eq!(p.windows[0].resets, [(2 * DAY, 33.0), (4 * DAY, 17.0)]);
        assert_eq!(used(&pools(&two("ChatGPT Subscription"), DAY)[0]), [("primary", 70.0)], "one plan nobody knows, and all count the same");
        // Only the session of Claude can be compared.
        let c = |email, plan, u| account(CLAUDE, email, plan, vec![win("five_hour", u, 0, SESSION), win("seven_day", u, 0, WEEK)]);
        let p = pools(&[c("a", "Claude Pro Subscription", 60.0), c("b", "Claude Max Subscription", 0.0)], 0).remove(0);
        assert_eq!((p.id.as_str(), used(&p)), ("claude", vec![("five_hour", 10.0), ("seven_day", 30.0)]));
    }
    #[test]
    fn without_a_week_there_is_no_session() {
        let first = |session, resets_at, week| pool(CLAUDE, vec![win("five_hour", session, resets_at, SESSION), win("seven_day", week, 3 * DAY, WEEK)], DAY).windows.remove(0);
        let w = first(20.0, DAY + HOUR, 100.0);
        assert_eq!((w.used, w.pace, &w.resets[..]), (100.0, None, &[(3 * DAY, 100.0)][..]));
        assert_eq!(first(20.0, 4 * DAY, 100.0).resets, [(3 * DAY, 80.0)]);
        assert_eq!(first(100.0, 4 * DAY, 100.0).resets, [(4 * DAY, 100.0)]);
        assert_eq!(first(20.0, 0, 100.0).resets, []);
        assert_eq!(first(20.0, DAY + HOUR, 99.0).used, 20.0);
        // Once the week has started over, the session counts again.
        assert_eq!(pool(CLAUDE, vec![win("five_hour", 20.0, 5 * DAY, SESSION), win("seven_day", 100.0, 3 * DAY, WEEK)], 3 * DAY).windows[0].used, 20.0);
    }
    #[test]
    fn compares_spending_with_time() {
        let at = |u: f32| pool(CODEX, vec![win("primary", u, 10 * DAY, 10 * DAY)], 5 * DAY).windows.remove(0);
        assert_eq!([56.0, 55.0, 45.0, 44.0].map(|u| at(u).pace.unwrap()), [Pace::Ahead, Pace::On, Pace::On, Pace::Under]);
        assert_eq!(at(1.0).gone, Some(0.5));
        let w = win("a", 80.0, 18000, 18000);
        assert_eq!((w.gone(9000), w.gone(-1), w.gone(18000)), (Some(0.5), Some(0.0), None));
        assert_eq!((w.current(18000).used, win("a", 80.0, 0, 0).current(5).used), (0.0, 80.0));
    }
    #[test]
    fn what_stands_for_the_whole_plan() {
        let main = |driver: &str, w: Vec<Window>, which| pool(driver, w, 0).main(which).unwrap().id.clone();
        let month = |id: &str, u| win(id, u, 0, 30 * DAY);
        let opus = Window { scoped: true, ..win("seven_day_opus", 99.0, 0, WEEK) };
        let claude = || vec![win("five_hour", 5.0, 0, SESSION), win("seven_day", 30.0, 0, WEEK), opus.clone(), month("monthly_spend", 90.0)];
        assert_eq!([Number::Fullest, Number::Session, Number::Week].map(|n| main(CLAUDE, claude(), n)), ["seven_day", "five_hour", "seven_day"]);
        assert_eq!(main(CLAUDE, vec![month("monthly_spend", 90.0)], Number::Week), "monthly_spend");
        assert_eq!(main(CODEX, vec![win("primary", 1.0, 0, WEEK), month("individual", 80.0)], Number::Session), "primary", "a plan without sessions");
        // Cursor's parts replace the total in the list.
        let p = pool("cursor", vec![month("totalPercentUsed", 50.0), month("autoPercentUsed", 10.0), month("apiPercentUsed", 90.0)], 0);
        assert_eq!((p.listed().count(), p.main(Number::Fullest).unwrap().used), (2, 50.0));
        // The families of Antigravity stay together.
        let p = pool("antigravity", vec![win("3p-5h", 0.0, 0, SESSION), win("gemini-weekly", 15.0, 0, WEEK), win("3p-weekly", 0.0, 0, WEEK), win("gemini-5h", 0.0, 0, SESSION)], 0);
        assert_eq!(p.windows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["gemini-5h", "gemini-weekly", "3p-5h", "3p-weekly"]);
    }
    #[test]
    fn the_first_providers_are_on_the_bar() {
        let all = pools(&["a", "a", "b", CLAUDE, "d"].map(|d| account(d, "", "", vec![])), 0);
        assert_eq!(all.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["claude", "a", "b", "d"]);
        let mut cfg = Ai::default();
        assert_eq!(seats(&cfg, &all), [Seat::Bar, Seat::Bar, Seat::Bar, Seat::Panel]);
        cfg.accounts = [("claude".to_string(), Seat::Hidden), ("d".to_string(), Seat::Bar)].into();
        assert_eq!(seats(&cfg, &all), [Seat::Hidden, Seat::Bar, Seat::Bar, Seat::Bar]);
    }
    #[test]
    fn codex_keeps_usage_without_reset_time() {
        let older = r#"{"payload":{"rate_limits":{"primary":{"used_percent":12,"resets_at":400},"secondary":{"used_percent":22,"resets_at":800}}}}"#;
        let latest = r#"{"payload":{"rate_limits":{"primary":{"used_percent":91,"window_minutes":300,"resets_at":null},"secondary":{"used_percent":53,"window_minutes":10080,"resets_at":900}}}}"#;
        let plan = codex(&format!("{older}\n{latest}"), 100).unwrap();
        assert_eq!(plan.windows, [win("primary", 91.0, 0, SESSION), win("secondary", 53.0, 900, WEEK)]);
        assert_eq!((plan.windows[0].current(1000).used, plan.windows[0].gone(100)), (91.0, None));
    }
    #[test]
    fn says_it_once() {
        assert_eq!([turn(89.0, 91.0), turn(91.0, 95.0), turn(95.0, 89.0), turn(95.0, 0.0), turn(0.0, 10.0)], [Some(Turn::NearlyOut), None, None, Some(Turn::Fresh), None]);
    }
}

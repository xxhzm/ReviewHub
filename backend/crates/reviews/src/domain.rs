use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    Hint,
    Manual,
    Required,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Decision {
    Pass,
    Fail,
    Review,
    Error,
    Timeout,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Ignored,
    Ready,
    Pending,
    Blocked,
    Review,
}
impl Mode {
    pub fn effect(self, d: Decision) -> Effect {
        use Decision::*;
        match (self, d) {
            (Self::Off, _) => Effect::Ignored,
            (Self::Hint, _) | (_, Pass) => Effect::Ready,
            (_, Error | Timeout) => Effect::Pending,
            (Self::Required, Fail) => Effect::Blocked,
            (_, Fail | Review) => Effect::Review,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Binding {
    pub agent_version_id: Uuid,
    pub commit: Mode,
    pub pr: Mode,
    pub premerge: Mode,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub dependency_only: bool,
    pub events: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub source: String,
    pub target: String,
    pub priority: i32,
    pub bindings: Vec<Binding>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Each,
    Push,
    Latest,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub commit_mode: Scope,
    pub bindings: Vec<Binding>,
    pub branches: Vec<Branch>,
    pub exceptions: bool,
    pub approvers: Vec<Uuid>,
    /// Optional display aliases. Never used for identity resolution.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mentions: BTreeMap<Uuid, String>,
}
pub fn glob(pattern: &str, text: &str) -> bool {
    let mut rest = text;
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(next) = rest.strip_prefix(first) else {
        return false;
    };
    rest = next;
    let mut more = parts.peekable();
    if more.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = more.next() {
        if more.peek().is_none() {
            return rest.ends_with(part);
        }
        let Some((_, after)) = rest.split_once(part) else {
            return false;
        };
        rest = after;
    }
    true
}
fn rank(b: &Branch) -> (u8, i32) {
    (
        u8::from(!b.target.contains('*')) + u8::from(!b.source.contains('*')),
        b.priority,
    )
}
impl Policy {
    pub fn select(&self, source: &str, target: &str) -> (&[Binding], String) {
        self.branches
            .iter()
            .filter(|b| glob(&b.source, source) && glob(&b.target, target))
            .max_by_key(|b| rank(b))
            .map(|b| {
                (
                    &b.bindings[..],
                    format!("{} → {} ({})", b.source, b.target, b.priority),
                )
            })
            .unwrap_or((&self.bindings, "默认规则".into()))
    }
    pub fn valid(&self) -> bool {
        // For prefix patterns overlap can be decided exactly.
        fn overlaps(a: &str, b: &str) -> bool {
            glob(a, b.trim_end_matches('*')) || glob(b, a.trim_end_matches('*'))
        }
        fn pattern(p: &str) -> bool {
            !p.is_empty() && p.len() <= 256 && !p.strip_suffix('*').unwrap_or(p).contains('*')
        }
        self.approvers.len() <= 32
            && self.mentions.iter().all(|(uid, name)| {
                self.approvers.contains(uid)
                    && !name.is_empty()
                    && name.len() <= 64
                    && name
                        .bytes()
                        .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'-' | b'_' | b'.'))
            })
            && self.branches.len() <= 32
            && self.branches.iter().enumerate().all(|(i, b)| {
                pattern(&b.source)
                    && pattern(&b.target)
                    && !self.branches[..i].iter().any(|a| {
                        rank(a) == rank(b)
                            && overlaps(&a.source, &b.source)
                            && overlaps(&a.target, &b.target)
                    })
            })
            && self.sets().all(|set| {
                let mut ids = HashSet::new();
                set.len() <= 32
                    && set.iter().all(|b| {
                        ids.insert(b.agent_version_id)
                            && b.include.len() + b.exclude.len() <= 64
                            && b.events
                                .iter()
                                .all(|x| matches!(x.as_str(), "push" | "pull"))
                    })
            })
    }
    pub fn sets(&self) -> impl Iterator<Item = &[Binding]> {
        std::iter::once(&self.bindings[..]).chain(self.branches.iter().map(|b| &b.bindings[..]))
    }
}
pub fn commit_set<'a>(scope: &Scope, shas: &'a [String]) -> &'a [String] {
    match scope {
        Scope::Each => shas,
        _ => &shas[shas.len().saturating_sub(1)..],
    }
}
pub fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64)
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
        && sha.bytes().any(|b| b != b'0')
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TaskState {
    Done,
    Skipped,
}
impl TaskState {
    pub fn finish(decision: Option<Decision>) -> Self {
        if decision.is_none() {
            Self::Skipped
        } else {
            Self::Done
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Delivery {
    Superseded,
    Sent,
    Error,
}
impl Delivery {
    pub fn finish(stale: bool, delivered: bool) -> Self {
        if stale {
            Self::Superseded
        } else if delivered {
            Self::Sent
        } else {
            Self::Error
        }
    }
}
#[derive(Default, Debug)]
pub struct Aggregate {
    pub pending: bool,
    pub error: bool,
    pub review: bool,
    pub failures: Vec<Uuid>,
}
impl Aggregate {
    pub fn record(&mut self, id: Uuid, mode: Mode, d: Decision, resolution: Option<&str>) {
        match mode.effect(d) {
            Effect::Pending => self.error = true,
            Effect::Review => match resolution {
                Some("APPROVED") => (),
                Some("REJECTED") => self.failures.push(id),
                _ => self.review = true,
            },
            Effect::Blocked => self.failures.push(id),
            _ => (),
        }
    }
    pub fn gate(&self, approved: bool, personal: bool) -> &'static str {
        if self.pending {
            "PENDING"
        } else if self.error {
            "ERROR"
        } else if personal && (self.review || !self.failures.is_empty()) {
            "PERSONAL_OVERRIDE"
        } else if self.review {
            "REVIEW"
        } else if self.failures.is_empty() {
            "ALLOWED"
        } else if approved {
            "APPROVED_EXCEPTION"
        } else {
            "BLOCKED"
        }
    }
}
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Request,
    Approve,
    Reject,
    Revoke,
    Withdraw,
}
impl Action {
    pub fn next(&self, state: &str) -> Option<&'static str> {
        match (self, state) {
            (Self::Request, "") => Some("PENDING"),
            (Self::Approve, "PENDING") => Some("APPROVED"),
            (Self::Reject, "PENDING") => Some("REJECTED"),
            (Self::Withdraw, "PENDING") => Some("WITHDRAWN"),
            (Self::Revoke, "APPROVED") => Some("REVOKED"),
            _ => None,
        }
    }
}
#[derive(Default, Debug, Deserialize)]
#[serde(default)]
pub struct Input {
    pub snapshot_id: Option<Uuid>,
    pub reason: String,
    pub plan: String,
    pub opinion: String,
    pub head: String,
    pub version: Option<i64>,
}
pub fn parse_comment(s: &str) -> Option<(Action, Option<i64>, Input)> {
    if s.len() > 4096
        || s.matches("/reviewhub").count() != 1
        || s.contains("\x60\x60\x60")
        || s.contains("~~~")
        || s.contains('\0')
    {
        return None;
    }
    let mut lines = s.lines();
    let first = lines.next()?.trim_end();
    if first == "/reviewhub request" {
        let reason = lines.next()?.strip_prefix("原因：")?.trim();
        let plan = lines.next()?.strip_prefix("补救计划：")?.trim();
        if reason.is_empty() || plan.is_empty() || lines.any(|l| !l.trim().is_empty()) {
            return None;
        }
        return Some((
            Action::Request,
            None,
            Input {
                reason: reason.into(),
                plan: plan.into(),
                ..Input::default()
            },
        ));
    }
    if lines.any(|l| !l.trim().is_empty()) {
        return None;
    }
    let mut args = first.strip_prefix("/reviewhub ")?.split_whitespace();
    let action = match args.next()? {
        "approve" => Action::Approve,
        "reject" => Action::Reject,
        "withdraw" => Action::Withdraw,
        "revoke" => Action::Revoke,
        _ => return None,
    };
    let code = args.next()?.strip_prefix("EX-")?.parse::<i64>().ok()?;
    if code < 1 {
        return None;
    }
    let mut input = Input::default();
    if matches!(action, Action::Approve | Action::Reject) {
        let head = args.next()?;
        if !(7..=64).contains(&head.len()) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        input.head = head.to_ascii_lowercase();
        input.opinion = args.collect::<Vec<_>>().join(" ");
        if input.opinion.is_empty() {
            return None;
        }
    } else if args.next().is_some() {
        return None;
    }
    Some((action, Some(code), input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::*;
    #[test]
    fn only_current_delivery_can_complete() {
        assert_eq!(TaskState::finish(None), TaskState::Skipped);
        assert_eq!(TaskState::finish(Some(Decision::Error)), TaskState::Done);
        assert_eq!(Delivery::finish(true, true), Delivery::Superseded);
        assert_eq!(Delivery::finish(false, false), Delivery::Error);
        assert_eq!(Delivery::finish(false, true), Delivery::Sent);
    }
    #[test]
    fn mode_matrix() {
        use Effect::{Blocked, Ignored, Pending, Ready, Review};
        for (mode, expected) in [
            (Mode::Off, [Ignored; 5]),
            (Mode::Hint, [Ready; 5]),
            (Mode::Manual, [Ready, Review, Review, Pending, Pending]),
            (Mode::Required, [Ready, Blocked, Review, Pending, Pending]),
        ] {
            assert_eq!(
                [Pass, Fail, Decision::Review, Error, Timeout].map(|d| mode.effect(d)),
                expected
            )
        }
    }
    #[test]
    fn a08_push_scope() {
        let shas: Vec<_> = (1..=25).map(|i| format!("{i:040x}")).collect();
        assert_eq!(commit_set(&Scope::Each, &shas).len(), 25);
        for mode in [Scope::Push, Scope::Latest] {
            assert_eq!(commit_set(&mode, &shas), &shas[24..]);
            assert!(commit_set(&mode, &[]).is_empty())
        }
        assert!(!valid_sha(&"0".repeat(40)));
        assert!(!valid_sha("abc"))
    }
    #[test]
    fn a12_mandatory_at_any_stage() {
        for failure in 0..3 {
            let mut a = Aggregate::default();
            for stage in 0..3 {
                a.record(
                    Uuid::new_v4(),
                    Mode::Required,
                    if stage == failure { Fail } else { Pass },
                    Some("APPROVED"),
                )
            }
            assert_eq!(a.gate(false, false), "BLOCKED");
            assert_eq!(a.gate(true, false), "APPROVED_EXCEPTION");
            assert_eq!(a.gate(false, true), "PERSONAL_OVERRIDE");
            a.record(Uuid::new_v4(), Mode::Required, Review, None);
            assert_eq!(a.gate(true, false), "REVIEW");
            a.record(Uuid::new_v4(), Mode::Required, Timeout, None);
            assert_eq!(a.gate(true, true), "ERROR");
        }
    }
    #[test]
    fn a13_hints_never_block() {
        let mut a = Aggregate::default();
        for d in [Fail, Review, Error, Timeout] {
            a.record(Uuid::new_v4(), Mode::Hint, d, None)
        }
        assert_eq!(a.gate(false, false), "ALLOWED");
        a.record(Uuid::new_v4(), Mode::Manual, Fail, Some("REJECTED"));
        assert_eq!(a.gate(false, false), "BLOCKED")
    }
    #[test]
    fn precedence_and_ambiguity() {
        let b = |source: &str, target: &str, priority| Branch {
            source: source.into(),
            target: target.into(),
            priority,
            bindings: vec![],
        };
        let mut p = Policy {
            branches: vec![
                b("f", "main", 0),
                b("*", "main", 9),
                b("feature*", "dev", 9),
            ],
            ..Policy::default()
        };
        assert!(p.valid());
        assert_eq!(p.select("f", "main").1, "f → main (0)");
        assert_eq!(p.select("x", "main").1, "* → main (9)");
        assert_eq!(p.select("a", "x").1, "默认规则");
        p.branches.push(b("f*", "dev", 9));
        assert!(!p.valid());
        assert!(glob("src/*.rs", "src/a/b.rs"));
        assert!(!glob("*.rs", "a.rs.bak"));
    }
    #[test]
    fn a15_strict_comment_grammar() {
        let cmd = "/reviewhub approve EX-104 a1b2c3d 允许跟踪 DEV-18";
        let (a, code, i) = parse_comment(cmd).unwrap();
        assert_eq!(a, Action::Approve);
        assert_eq!(code, Some(104));
        assert_eq!(i.head, "a1b2c3d");
        for bad in [
            format!("> {cmd}"),
            format!("    {cmd}"),
            format!("{cmd}\n{cmd}"),
            format!("~~~\n{cmd}\n~~~"),
            format!("请处理 {cmd}"),
            "/reviewhub approve EX-104 a1b2c3d".into(),
            "/reviewhub revoke EX-104 extra".into(),
            "/reviewhub request\n原因：测试".into(),
        ] {
            assert!(parse_comment(&bad).is_none(), "{bad}")
        }
        for ok in [
            "/reviewhub request\n原因：测试\n补救计划：回滚",
            "/reviewhub reject EX-15 1234567 请补材料",
            "/reviewhub withdraw EX-1",
            "/reviewhub revoke EX-22",
        ] {
            assert!(parse_comment(ok).is_some())
        }
    }
    #[test]
    fn a16_terminals_never_reusable() {
        for closed in ["USED", "EXPIRED", "REVOKED", "REJECTED", "WITHDRAWN"] {
            for a in [
                Action::Request,
                Action::Approve,
                Action::Reject,
                Action::Revoke,
                Action::Withdraw,
            ] {
                assert_eq!(a.next(closed), None)
            }
        }
        assert_eq!(Action::Revoke.next("APPROVED"), Some("REVOKED"));
        assert_eq!(Action::Withdraw.next("APPROVED"), None);
        assert_eq!(Action::Approve.next("APPROVED"), None);
        assert_eq!(Action::Approve.next("PENDING"), Some("APPROVED"));
    }
}

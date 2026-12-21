//! Rules that djLint writes as Python modules rather than patterns, each in
//! a file named after its code. See docs/PORTING.md.

use crate::engine::{Doc, LintError};
use crate::patterns::Rule;

type RuleFn = fn(&Rule, &Doc) -> Vec<LintError>;

/// Declare the modules, and `rule_of_code` to find their `run` functions.
macro_rules! rules {
    ($($module:ident $code:literal,)*) => {
        $(mod $module;)*

        fn rule_of_code(code: &str) -> Option<RuleFn> {
            match code {
                $($code => Some($module::run),)*
                _ => None,
            }
        }
    };
}

rules! {
    d058 "D058",
    d059 "D059",
    h009 "H009",
    h012 "H012",
    h014 "H014",
    h016 "H016",
    h022 "H022",
    h025 "H025",
    h036 "H036",
    h037 "H037",
    h041 "H041",
    h042 "H042",
    h044 "H044",
    h047 "H047",
    h048 "H048",
    h051 "H051",
    h053 "H053",
    h054 "H054",
    h057 "H057",
    t001 "T001",
    t002 "T002",
    t003 "T003",
    t027 "T027",
    t038 "T038",
    t039 "T039",
    t041 "T041",
    t042 "T042",
    t043 "T043",
    t044 "T044",
    t045 "T045",
}

/// The rule that a Python module of djLint holds: `djlint.rules.H014`.
fn rule_of_module(module: &str) -> Option<RuleFn> {
    rule_of_code(module.strip_prefix("djlint.rules.")?)
}

pub fn exists(module: &str) -> bool {
    rule_of_module(module).is_some()
}

pub fn run(module: &str, rule: &Rule, doc: &Doc) -> Vec<LintError> {
    rule_of_module(module).map_or_else(Vec::new, |run| run(rule, doc))
}

#[cfg(test)]
mod tests {
    use crate::patterns::{DATA_SET, RuleKind};

    #[test]
    fn every_module_of_djlint_is_ported() {
        for rule in &DATA_SET.rules {
            if let RuleKind::Module(module) = &rule.kind {
                assert!(super::exists(module), "{module} has no port in src/rules/");
            }
        }
    }
}

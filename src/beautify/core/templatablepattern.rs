//! A `Pattern` that reads template tags (`{{ }}`, `{% %}`, `<? ?>`, ...)
//! as part of the text it matches (`jsbeautifier/core/templatablepattern.py`).

use std::rc::Rc;

use super::inputscanner::InputScanner;
use super::pattern::{Pat, Pattern, lit_at};

/// One flag per templating language.
#[derive(Clone, Copy, Default)]
pub struct TemplateNames {
    pub django: bool,
    pub erb: bool,
    pub handlebars: bool,
    pub php: bool,
    pub smarty: bool,
    pub angular: bool,
}

impl TemplateNames {
    fn set(&mut self, language: &str, value: bool) {
        match language {
            "django" => self.django = value,
            "erb" => self.erb = value,
            "handlebars" => self.handlebars = value,
            "php" => self.php = value,
            "smarty" => self.smarty = value,
            "angular" => self.angular = value,
            _ => {}
        }
    }
}

/// `<\?(?:[= ]|php)`
fn php_start(text: &[char], pos: usize) -> Option<usize> {
    let after = lit_at(text, pos, "<?")?;
    match text.get(after) {
        Some('=' | ' ') => Some(after + 1),
        _ => lit_at(text, after, "php"),
    }
}

/// `<%[^%]`
fn erb_start(text: &[char], pos: usize) -> Option<usize> {
    let after = lit_at(text, pos, "<%")?;
    text.get(after).filter(|&&c| c != '%').map(|_| after + 1)
}

/// `[^%]%>`
fn erb_end(text: &[char], pos: usize) -> Option<usize> {
    text.get(pos).filter(|&&c| c != '%')?;
    lit_at(text, pos + 1, "%>")
}

/// The readers of each kind of template tag.
struct TemplatePatterns {
    handlebars_comment: Pattern,
    handlebars_unescaped: Pattern,
    handlebars: Pattern,
    php: Pattern,
    erb: Pattern,
    django: Pattern,
    django_value: Pattern,
    django_comment: Pattern,
}

impl TemplatePatterns {
    fn new() -> TemplatePatterns {
        let pattern = Pattern::new();
        TemplatePatterns {
            handlebars_comment: pattern
                .starting_with(Pat::Lit("{{!--"))
                .until_after(Pat::Lit("--}}")),
            handlebars_unescaped: pattern
                .starting_with(Pat::Lit("{{{"))
                .until_after(Pat::Lit("}}}")),
            handlebars: pattern
                .starting_with(Pat::Lit("{{"))
                .until_after(Pat::Lit("}}")),
            php: pattern
                .starting_with(Pat::Func(php_start))
                .until_after(Pat::Lit("?>")),
            erb: pattern
                .starting_with(Pat::Func(erb_start))
                .until_after(Pat::Func(erb_end)),
            // django conflicts with handlebars a bit.
            django: pattern
                .starting_with(Pat::Lit("{%"))
                .until_after(Pat::Lit("%}")),
            django_value: pattern
                .starting_with(Pat::Lit("{{"))
                .until_after(Pat::Lit("}}")),
            django_comment: pattern
                .starting_with(Pat::Lit("{#"))
                .until_after(Pat::Lit("#}")),
        }
    }
}

#[derive(Clone)]
pub struct TemplatablePattern {
    pattern: Pattern,
    /// Any template tag start, or the `until` pattern: what plain text is
    /// read up to.
    template_pattern: Pat,
    disabled: TemplateNames,
    excluded: TemplateNames,
    patterns: Rc<TemplatePatterns>,
}

impl TemplatablePattern {
    pub fn new() -> TemplatablePattern {
        let mut result = TemplatablePattern {
            pattern: Pattern::new(),
            template_pattern: Pat::Any(Rc::from(Vec::new())),
            disabled: TemplateNames::default(),
            excluded: TemplateNames::default(),
            patterns: Rc::new(TemplatePatterns::new()),
        };
        result.update();
        result
    }

    /// Enables exactly the languages listed in the `templating` option.
    /// jsbeautifier 2.0.3 cannot enable smarty here (it fails with an
    /// `AttributeError`); the options refuse it before this is reached.
    pub fn read_options(&self, templating: &[String]) -> TemplatablePattern {
        let mut result = self.clone();
        for language in ["django", "erb", "handlebars", "php", "smarty", "angular"] {
            result
                .disabled
                .set(language, !templating.iter().any(|t| t == language));
        }
        result.update();
        result
    }

    #[allow(dead_code)] // part of the Python API, used by the html beautifier
    pub fn disable(&self, language: &str) -> TemplatablePattern {
        let mut result = self.clone();
        result.disabled.set(language, true);
        result.update();
        result
    }

    #[allow(dead_code)] // part of the Python API, used by the html beautifier
    pub fn exclude(&self, language: &str) -> TemplatablePattern {
        let mut result = self.clone();
        result.excluded.set(language, true);
        result.update();
        result
    }

    pub fn starting_with(&self, pattern: Pat) -> TemplatablePattern {
        self.with(self.pattern.starting_with(pattern))
    }

    pub fn matching(&self, pattern: Pat) -> TemplatablePattern {
        self.with(self.pattern.matching(pattern))
    }

    pub fn until(&self, pattern: Pat) -> TemplatablePattern {
        self.with(self.pattern.until(pattern))
    }

    fn with(&self, pattern: Pattern) -> TemplatablePattern {
        let mut result = self.clone();
        result.pattern = pattern;
        result.update();
        result
    }

    pub fn read(&self, input: &mut InputScanner) -> String {
        let starting = self.pattern.starting.as_ref();
        let mut result = match &self.pattern.matching {
            Some(_) => input.read(starting, None, false),
            None => input.read(starting, Some(&self.template_pattern), false),
        };

        let mut next = self.read_template(input);
        while !next.is_empty() {
            match &self.pattern.matching {
                Some(matching) => next.push_str(&input.read(Some(matching), None, false)),
                None => next.push_str(&input.read_until(&self.template_pattern, false)),
            }
            result.push_str(&next);
            next = self.read_template(input);
        }

        if self.pattern.until_after
            && let Some(until) = &self.pattern.until
        {
            result.push_str(&input.read_until_after(until));
        }
        result
    }

    /// Rebuilds the template pattern (`__set_templated_pattern`).
    fn update(&mut self) {
        let mut items: Vec<Pat> = Vec::new();
        if !self.disabled.php {
            items.push(Pat::Func(php_start));
        }
        if !self.disabled.handlebars {
            items.push(Pat::Lit("{{"));
        }
        if !self.disabled.erb {
            items.push(Pat::Func(erb_start));
        }
        if !self.disabled.django {
            items.push(Pat::Lit("{%"));
            // The starting pattern for django is more complex because it
            // has different patterns for value, comment, and other sections.
            items.push(Pat::Lit("{{"));
            items.push(Pat::Lit("{#"));
        }
        if let Some(until) = &self.pattern.until {
            items.push(until.clone());
        }
        self.template_pattern = Pat::Any(Rc::from(items));
    }

    fn read_template(&self, input: &mut InputScanner) -> String {
        let p = &self.patterns;
        let mut resulting_string = String::new();
        let c = input.peek(0);
        if c == Some('<') {
            let peek1 = input.peek(1);
            if !self.disabled.php && !self.excluded.php && peek1 == Some('?') {
                resulting_string = p.php.read(input);
            }
            if resulting_string.is_empty()
                && !self.disabled.erb
                && !self.excluded.erb
                && peek1 == Some('%')
            {
                resulting_string = p.erb.read(input);
            }
        } else if c == Some('{') {
            if !self.disabled.handlebars && !self.excluded.handlebars {
                for pattern in [
                    &p.handlebars_comment,
                    &p.handlebars_unescaped,
                    &p.handlebars,
                ] {
                    if resulting_string.is_empty() {
                        resulting_string = pattern.read(input);
                    }
                }
            }
            if !self.disabled.django {
                // django conflicts with handlebars a bit.
                if !self.excluded.django && !self.excluded.handlebars && resulting_string.is_empty()
                {
                    resulting_string = p.django_value.read(input);
                }
                if !self.excluded.django {
                    for pattern in [&p.django_comment, &p.django] {
                        if resulting_string.is_empty() {
                            resulting_string = pattern.read(input);
                        }
                    }
                }
            }
        }
        resulting_string
    }
}

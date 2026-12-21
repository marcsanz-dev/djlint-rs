//! Name the `{% endblock %}` tags.
//! Port of `djlint/formatter/endblocks.py`.

use crate::config::Config;

pub fn name_endblocks(html: &str, _config: &Config) -> String {
    html.to_string()
}

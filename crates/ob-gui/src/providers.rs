//! What the window links of the providers: how each language's files are coloured.

use ob_syntax::Highlights;

pub(crate) const HIGHLIGHTS: Highlights = Highlights::new(&[
    ob_provider_rust_syntax::HIGHLIGHTS,
    ob_provider_typescript_highlight::HIGHLIGHTS,
    ob_provider_languages_highlight::HIGHLIGHTS,
]);

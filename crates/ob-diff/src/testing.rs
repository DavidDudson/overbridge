//! The languages the unit tests read.

use ob_lang::Languages;

pub(crate) const LANGUAGES: Languages = Languages::new(&[
    ob_provider_rust::DIFF,
    ob_provider_typescript::DIFF,
    ob_provider_languages::DIFF,
]);

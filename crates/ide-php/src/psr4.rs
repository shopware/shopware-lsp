//! Check Composer-derived names before inserting them into PHP source.
pub(crate) fn valid_name(name: &str) -> bool {
    name.contains('\\')
        && name.split('\\').all(|part| {
            !part.is_empty()
                && part.bytes().enumerate().all(|(i, b)| {
                    b == b'_'
                        || b.is_ascii_alphabetic()
                        || b >= 128
                        || (i != 0 && b.is_ascii_digit())
                })
        })
}

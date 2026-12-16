//! POSIX shell quoting for remote command strings.
//!
//! Every command string sent to the server shell (over SSH or through a
//! provisioning connector) quotes untrusted values with this one helper, so
//! workstation commands and provisioning operations cannot drift apart.

/// Quotes `value` as one literal POSIX shell word.
///
/// Single quotes survive every shell metacharacter except the single quote
/// itself, which closes the quote; the `'\''` idiom reopens it. A `NUL` byte
/// cannot appear in a process argument, so it is not handled.
#[must_use]
pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

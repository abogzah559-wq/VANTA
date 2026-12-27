//! Argument escaping for direct Windows process launches, never cmd.exe.
//!
//! A port of Muelle 0.1.34's `crates/muelle-shell/src/command_line.rs` (MIT).

/// `value` as one argument `CommandLineToArgvW` reads back unchanged,
/// trailing backslashes included.
pub(crate) fn quote(value: &str) -> String {
    let mut result = String::from("\"");
    let mut slashes = 0;
    for c in value.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        result.extend(std::iter::repeat_n(
            '\\',
            if c == '"' { slashes * 2 + 1 } else { slashes },
        ));
        result.push(c);
        slashes = 0;
    }
    result.extend(std::iter::repeat_n('\\', slashes * 2));
    result.push('"');
    result
}

#[cfg(test)]
mod tests;

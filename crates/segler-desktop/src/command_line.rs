//! What is answered on the command line without opening a window.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const VERSION: &str = concat!("segler-desktop ", env!("CARGO_PKG_VERSION"));

const HELP: &str = "\
edit DocLang documents as a reader sees them

Usage: segler-desktop [FILE]

Options:
  -h, --help     Print help
  -V, --version  Print version";

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    text: String,
    /// Whether what was asked for is not understood.
    refused: bool,
}

/// Answer `--help`, `--version` or an option there is not, and end the
/// process. Comes back where a window is to open.
pub fn answer() {
    let Some(answer) = answer_to(std::env::args_os().skip(1)) else {
        return;
    };
    if !heard() {
        rfd::MessageDialog::new()
            .set_title("segler-desktop")
            .set_description(&answer.text)
            .show();
    } else if answer.refused {
        eprintln!("{}", answer.text);
    } else {
        println!("{}", answer.text);
    }
    std::process::exit(if answer.refused { 2 } else { 0 });
}

/// The paths named on the command line. `--` before them lets the first begin
/// with a hyphen.
pub fn documents() -> impl Iterator<Item = PathBuf> {
    let mut arguments = std::env::args_os().skip(1).peekable();
    arguments.next_if(|argument| argument == "--");
    arguments.map(PathBuf::from)
}

/// Whether what is printed goes anywhere. A Windows application is given no
/// console, and has somewhere to print only where its output is redirected.
fn heard() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle as _;
        !std::io::stdout().as_raw_handle().is_null()
    }
    #[cfg(not(windows))]
    true
}

/// What is said instead of opening a window, if anything is. A path that
/// begins with a hyphen is a path where there is one by that name, and so is
/// everything after `--`.
fn answer_to(arguments: impl Iterator<Item = OsString>) -> Option<Answer> {
    for argument in arguments {
        let Some(option) = argument.to_str() else {
            continue;
        };
        let text = match option {
            "--" => return None,
            "-h" | "--help" => format!("{VERSION}: {HELP}"),
            "-V" | "--version" => VERSION.to_owned(),
            _ if is_option(option) && !Path::new(option).exists() => {
                return Some(Answer {
                    text: format!(
                        "segler-desktop: unknown option {option}\nTry segler-desktop --help."
                    ),
                    refused: true,
                });
            }
            _ => continue,
        };
        return Some(Answer {
            text,
            refused: false,
        });
    }
    None
}

/// Whether an argument is written as an option is. A hyphen on its own, or
/// before a number, is not one, and macOS gives an application settings that
/// begin with one.
fn is_option(argument: &str) -> bool {
    let named = argument
        .strip_prefix('-')
        .is_some_and(|rest| rest.starts_with(|first: char| first == '-' || first.is_alphabetic()));
    let setting = cfg!(target_os = "macos")
        && ["-NS", "-Apple", "-psn"]
            .iter()
            .any(|setting| argument.starts_with(setting));
    named && !setting
}

#[cfg(test)]
mod tests {
    use super::{VERSION, answer_to};

    fn asked(arguments: &[&str]) -> Option<(String, bool)> {
        answer_to(arguments.iter().map(std::ffi::OsString::from))
            .map(|answer| (answer.text, answer.refused))
    }

    #[test]
    fn help_and_version_open_no_window() {
        for option in ["-h", "--help"] {
            let (text, refused) = asked(&[option]).expect("an answer");
            assert!(text.contains("Usage: segler-desktop") && !refused);
        }
        for option in ["-V", "--version"] {
            assert_eq!(asked(&[option]), Some((VERSION.to_owned(), false)));
        }
    }

    #[test]
    fn an_option_there_is_not_is_refused_by_name() {
        let (text, refused) = asked(&["--no-such-option"]).expect("an answer");
        assert!(text.contains("--no-such-option") && refused);
    }

    #[test]
    fn anything_else_opens_a_window() {
        assert_eq!(asked(&[]), None);
        assert_eq!(asked(&["a file", "-", "-3,5"]), None);
        assert_eq!(asked(&["--", "--help"]), None);
    }
}

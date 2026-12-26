//! The window's arguments: the map to open (`Open with` and the command line pass it),
//! `--control PORT`, the token its clients must send (`--control-token`) and the automation roots
//! that confine what its control channel may touch.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use craft_mcp::automation::{RootFlags, Roots};
use craft_mcp::control_auth::{Token, option_name, take_token_flag};

/// What the window was started with.
#[derive(Debug, Default)]
pub struct Launch {
    /// The map to open, if any.
    pub file: Option<PathBuf>,
    /// The loopback control channel's port (`--control PORT`).
    pub control: Option<u16>,
    /// The token the user chose for that channel (`--control-token`); none: the variable, else a
    /// generated one ([`super::control::Control::start`]).
    pub token: Option<Token>,
    /// The folders the control channel's commands may read and write.
    pub roots: RootFlags,
}

/// Whether `arg` begins with `-` and says more than that.
pub fn is_option(arg: &str) -> bool {
    arg.len() > 1 && arg.starts_with('-')
}

/// The roots of `flags`. What begins with `-` is no folder but the next option, whose flag had none, and is not
/// repeated: its value may be the control token.
pub fn roots(flags: &RootFlags) -> Result<Option<Roots>, String> {
    if flags.read.iter().chain(&flags.write).any(|folder| folder.starts_with('-')) {
        return Err("--automation-read-root and --automation-write-root need a folder (`./-name` for one that begins with `-`)".into());
    }
    flags.roots()
}

/// Parse the window's arguments. The root flags and `--control-token` are the suite's (they may
/// come before or after `--control`, and as `--flag=VALUE`), so one client configuration works in
/// every app of the suite.
///
/// What begins with `-` is an option, and one the app does not have is refused: taken for a file, it
/// would open a window. (With a single `-`, a file of that name in the current folder is that file.)
/// After `--` everything is a file. A file's name need not be valid text. A window has one map: a second
/// path is an error. No error here repeats a value: one in the wrong place may be the control token.
pub fn parse(args: &[OsString]) -> Result<Launch, String> {
    parse_with(args, Path::is_file)
}

/// [`parse`], where `is_file` says whether a path is a file.
fn parse_with(args: &[OsString], is_file: impl Fn(&Path) -> bool) -> Result<Launch, String> {
    let end = args.iter().position(|arg| arg == "--").unwrap_or(args.len());
    let (options, files) = args.split_at(end);
    // The suite's flags are taken out of text. A name that is not text goes among them as its place,
    // after a NUL, which no argument can have.
    let mut typed = Vec::with_capacity(options.len());
    for (n, arg) in options.iter().enumerate() {
        typed.push(match arg.to_str() {
            Some(text) => text.to_owned(),
            None if arg.as_encoded_bytes().starts_with(b"--") || (arg.as_encoded_bytes().starts_with(b"-") && !is_file(Path::new(arg))) => {
                return Err(format!("`{}` is not valid text", option_name(&arg.to_string_lossy())));
            }
            None => format!("\0{n}"),
        });
    }
    let named = |typed: &str| typed.strip_prefix('\0').and_then(|n| options.get(n.parse::<usize>().ok()?)).map(PathBuf::from);
    let (token, rest) = take_token_flag(typed)?;
    let (roots, rest) = RootFlags::take(&rest)?;
    if roots.read.iter().chain(&roots.write).any(|folder| named(folder).is_some()) {
        return Err("--automation-read-root and --automation-write-root need a folder whose name is valid text".into());
    }
    let mut named_files: Vec<PathBuf> = vec![];
    let mut control = None;
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--control" => control = Some(port(it.next().ok_or("--control needs a port")?)?),
            other if is_option(other) => match other.strip_prefix("--control=") {
                Some(inline) => control = Some(port(inline)?),
                None if !other.starts_with("--") && is_file(Path::new(other)) => named_files.push(PathBuf::from(other)),
                None => return Err(format!("unknown option `{}` (`localmindmap --help` lists them)", option_name(other))),
            },
            other => named_files.push(named(other).unwrap_or_else(|| PathBuf::from(other))),
        }
    }
    let mut files = named_files.into_iter().chain(files.iter().skip(1).map(PathBuf::from));
    let file = files.next();
    // One map per window: a second path is a mistake, not something to guess about.
    if files.next().is_some() {
        return Err("a window opens one map, and more than one path was given (a path with spaces goes in quotes)".into());
    }
    if control.is_none() && !roots.is_empty() {
        return Err("--automation-read-root and --automation-write-root confine the control channel: start the app with `--control PORT`".into());
    }
    if control.is_none() && token.is_some() {
        return Err("--control-token is the control channel's token: start the app with `--control PORT`".into());
    }
    Ok(Launch { file, control, token, roots })
}

fn port(raw: &str) -> Result<u16, String> {
    raw.parse().ok().filter(|port| *port != 0).ok_or_else(|| "--control needs a port: 1 to 65535".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    /// A file name that is not valid text.
    fn not_text(before: &str) -> OsString {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&before.encode_utf16().chain([0xD800]).collect::<Vec<u16>>())
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(before.bytes().chain([0xFF]).collect())
        }
    }

    #[test]
    fn a_plain_path_is_the_map_to_open() {
        let launch = parse(&args(&["C:/mapas/a.tmind"])).expect("a map");
        assert_eq!(launch.file, Some(PathBuf::from("C:/mapas/a.tmind")));
        assert!(launch.control.is_none());
        assert!(parse(&args(&[])).is_ok(), "no arguments at all opens the empty window");
    }

    #[test]
    fn control_takes_a_port_and_may_come_before_the_map() {
        let launch = parse(&args(&["--control", "7979", "a.tmind"])).expect("a control port");
        assert_eq!(launch.control, Some(7979));
        assert_eq!(launch.file, Some(PathBuf::from("a.tmind")));
        assert_eq!(parse(&args(&["--control=7980"])).expect("inline").control, Some(7980));
        for bad in ["0", "65536", "abc", "-1"] {
            assert!(parse(&args(&["--control", bad])).is_err(), "{bad}");
        }
        assert!(parse(&args(&["--control"])).is_err());
        assert!(parse(&args(&["--nope"])).is_err());
    }

    #[test]
    fn the_roots_belong_to_the_control_channel() {
        let launch = parse(&args(&["--control", "7979", "--automation-read-root", "in", "--automation-write-root=out"])).expect("roots with control");
        assert_eq!(launch.roots.read, ["in"]);
        assert_eq!(launch.roots.write, ["out"]);
        let e = parse(&args(&["--automation-write-root", "out"])).unwrap_err();
        assert!(e.contains("confine the control channel") && e.contains("--control"), "{e}");
    }

    #[test]
    fn the_control_token_belongs_to_the_control_channel() {
        let chosen = "a-token-the-user-chose-0123456789";
        let launch = parse(&args(&["--control-token", chosen, "--control", "7979", "a.tmind"])).expect("a token with control");
        assert_eq!(launch.token, Some(Token::parse(chosen).expect("a token")));
        assert_eq!(launch.control, Some(7979));
        assert_eq!(launch.file, Some(PathBuf::from("a.tmind")));
        let inline = parse(&args(&["--control=7979", &format!("--control-token={chosen}")])).expect("inline");
        assert!(inline.token.is_some());
        assert!(parse(&args(&["--control", "7979"])).expect("no token").token.is_none());
        let e = parse(&args(&["--control-token", chosen])).unwrap_err();
        assert!(e.contains("--control PORT") && !e.contains(chosen), "{e}");
    }

    #[test]
    fn an_invalid_control_token_is_refused_without_repeating_it() {
        for bad in [
            &["--control", "7979", "--control-token", "short"][..],
            &["--control", "7979", "--control-token"],
            &["--control", "7979", "--control-token", "--automation-read-root", "in"],
        ] {
            let e = parse(&args(bad)).unwrap_err();
            assert!(e.contains("--control-token"), "{e}");
            assert!(!e.contains("short"), "{e}");
        }
        let twice = ["--control", "7979", "--control-token", "a-token-the-user-chose-0123456789", "--control-token=another-token-0123456789"];
        assert!(parse(&args(&twice)).unwrap_err().contains("twice"));
    }

    /// A mistyped option opens no window, and its message has its name alone: what comes with it may be the token.
    #[test]
    fn an_unknown_option_is_refused_by_its_name_alone() {
        let token = "a-token-the-user-chose-0123456789";
        for (typed, name) in [
            (format!("--control-tokn={token}"), "`--control-tokn`"),
            (format!("--control-token:{token}"), "`--control-token`"),
            ("-x".into(), "`-x`"),
            ("--nope".into(), "`--nope`"),
        ] {
            for line in [vec![typed.as_str()], vec!["a.tmind", &typed], vec!["--control", "7979", &typed]] {
                let e = parse(&args(&line)).unwrap_err();
                assert!(e.contains("unknown option") && e.contains(name) && !e.contains(token), "{e}");
            }
        }
        // The value of `--control`, neither.
        for line in [vec!["--control", token], vec!["--control=a-token-the-user-chose-0123456789"]] {
            let e = parse(&args(&line)).unwrap_err();
            assert!(e.contains("--control needs a port") && !e.contains(token), "{e}");
        }
    }

    /// Another mistake than an unknown option, and with its own message; what it was given is not repeated either.
    #[test]
    fn a_second_map_is_refused_without_repeating_it() {
        for line in
            [&["a.tmind", "b.tmind"][..], &["a.tmind", "--", "b.tmind"], &["--", "a.tmind", "b.tmind"], &["--control=7979", "a.tmind", "b.tmind"]]
        {
            let e = parse(&args(line)).unwrap_err();
            assert!(e.contains("one map") && !e.contains("unknown option") && !e.contains(".tmind"), "{line:?}: {e}");
        }
        assert!(parse_with(&args(&["a.tmind", "-b.tmind"]), |_| true).unwrap_err().contains("one map"));
    }

    #[test]
    fn two_dashes_end_the_options() {
        let file = |line: &[&str]| parse(&args(line)).expect("a file").file;
        assert_eq!(file(&["--", "-draft.tmind"]), Some(PathBuf::from("-draft.tmind")));
        assert_eq!(file(&["--", "--control"]), Some(PathBuf::from("--control")));
        assert_eq!(file(&["--", "mcp"]), Some(PathBuf::from("mcp")));
        assert_eq!(file(&["--"]), None);
        assert_eq!(file(&["-"]), Some(PathBuf::from("-")), "a `-` alone is a name");
        let launch = parse(&args(&["--control", "7979", "--", "--control-token"])).expect("a port and a file");
        assert_eq!((launch.control, launch.token.is_some(), launch.file), (Some(7979), false, Some(PathBuf::from("--control-token"))));
    }

    /// With one dash, a file that is there is opened; an option of the app, or anything with two, is never a file.
    #[test]
    fn a_file_whose_name_begins_with_one_dash_is_opened_when_it_is_there() {
        let there = |line: &[&str]| parse_with(&args(line), |_| true);
        assert_eq!(there(&["-x.tmind"]).expect("a file").file, Some(PathBuf::from("-x.tmind")));
        assert!(there(&["--x.tmind"]).unwrap_err().contains("unknown option"));
        assert!(parse_with(&args(&["-x.tmind"]), |_| false).unwrap_err().contains("unknown option `-x`"));
        let name = not_text("-x");
        assert_eq!(parse_with(std::slice::from_ref(&name), |_| true).expect("a file").file, Some(PathBuf::from(&name)));
        parse_with(&[name], |_| false).expect_err("no such file");
        parse_with(&[not_text("--x")], |_| true).expect_err("two dashes");
    }

    /// A root flag with no folder takes the next option for one, and doesn't repeat the token in it.
    #[test]
    fn a_root_that_begins_with_a_dash_is_not_repeated() {
        let token = "a-token-the-user-chose-0123456789";
        for flag in ["--automation-read-root", "--automation-write-root"] {
            let launch = parse(&args(&["--control=7979", flag, &format!("--control-tokn={token}")])).expect("a folder, so far");
            let e = roots(&launch.roots).unwrap_err();
            assert!(e.contains(flag) && !e.contains(token), "{e}");
        }
    }

    /// A file whose name is not valid text opens as any other; in the place of a value it is an error.
    #[test]
    fn a_file_name_that_is_not_text_is_taken_whole() {
        let name = not_text("mapa");
        for line in [vec![name.clone()], vec!["--".into(), name.clone()], vec!["--control=7979".into(), name.clone()]] {
            assert_eq!(parse(&line).expect("a file").file, Some(PathBuf::from(&name)), "{line:?}");
        }
        for (line, said) in [
            (vec!["--control".into(), name.clone()], "--control needs a port"),
            (vec!["--control=7979".into(), "--automation-read-root".into(), name], "valid text"),
            (vec!["--control=7979".into(), "--control-token".into(), not_text("short")], "--control-token"),
            (vec![not_text("--control-token=short")], "`--control-token` is not valid text"),
        ] {
            let e = parse(&line).unwrap_err();
            assert!(e.contains(said) && !e.contains("short") && !e.contains('\0'), "{e:?}");
        }
    }
}

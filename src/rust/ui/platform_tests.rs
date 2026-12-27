use super::browser_command;

#[test]
fn shell_metacharacters_stay_inside_one_browser_argument() {
    let url = "https://example.com/?a=1&calc.exe|b^c#d";
    let command = browser_command(url).unwrap();

    let program = command.get_program().to_string_lossy().to_lowercase();
    assert!(!program.starts_with("cmd"), "{program}");
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args.last().unwrap().to_str(), Some(url));
    assert_eq!(args.len(), if cfg!(windows) { 2 } else { 1 });
}

#[test]
fn only_web_links_are_opened() {
    for url in ["https://example.com", "HTTP://example.com"] {
        assert!(browser_command(url).is_ok(), "{url}");
    }
    for url in [
        "",
        "calc.exe",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "https://example.com/ --flag",
        "https://example.com/\"x",
    ] {
        assert!(browser_command(url).is_err(), "{url}");
    }
}

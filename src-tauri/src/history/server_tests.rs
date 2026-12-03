use super::*;

fn scrubber() -> Scrubber {
    Scrubber::new(Vec::new(), &[]).0
}

fn texts(v: &[ServerCommand]) -> Vec<&str> {
    v.iter().map(|c| c.text.as_str()).collect()
}

#[test]
fn script_has_no_single_quotes_inside() {
    let s = script();
    assert!(s.starts_with("sh -c '") && s.ends_with('\''));
    assert_eq!(s.matches('\'').count(), 2);
}

#[test]
fn bash_newest_first_once() {
    let out = format!("{MARK}.bash_history\nls\n#1700000000\ngit pull\nls\ndf -h\n");
    let got = parse(&out, &scrubber());
    assert_eq!(texts(&got), ["df -h", "ls", "git pull"]);
    assert!(got.iter().all(|c| c.source == "bash"));
}

#[test]
fn zsh_extended_and_continued() {
    let out = format!("{MARK}.zsh_history\n: 1700000000:0;cd /srv\n: 1700000001:2;echo a \\\nb\nuptime\n");
    let got = parse(&out, &scrubber());
    assert_eq!(texts(&got), ["uptime", "echo a \nb", "cd /srv"]);
}

#[test]
fn fish_unescaped() {
    let out = format!("{MARK}.local/share/fish/fish_history\n- cmd: ls -la\n  when: 1700000000\n- cmd: printf a\\nb \\\\x\n  when: 1700000001\n  paths:\n    - /tmp\n");
    let got = parse(&out, &scrubber());
    assert_eq!(texts(&got), ["printf a\nb \\x", "ls -la"]);
    assert_eq!(got[0].source, "fish");
}

#[test]
fn atuin_wins_and_is_sorted_by_time() {
    let out = format!(
        "{MARK}atuin\n2026-12-03 10:00:02\tkubectl get pods\n2026-12-03 10:00:01\tfor i in 1 2; do\necho $i; done\n{MARK}.bash_history\nls\nls\nls\nls\n"
    );
    let got = parse(&out, &scrubber());
    assert_eq!(texts(&got), ["kubectl get pods", "for i in 1 2; do\necho $i; done"]);
    assert_eq!(got[0].source, "atuin");
}

#[test]
fn longest_file_when_no_atuin() {
    let out = format!("{MARK}.zsh_history\nwhoami\n{MARK}.bash_history\nls\npwd\n");
    assert_eq!(parse(&out, &scrubber())[0].source, "bash");
}

#[test]
fn empty_atuin_falls_back() {
    let out = format!("{MARK}atuin\n{MARK}.bash_history\nls\n");
    assert_eq!(texts(&parse(&out, &scrubber())), ["ls"]);
}

#[test]
fn secrets_are_left_out() {
    let out = format!("{MARK}.bash_history\nmysql -u root --password=hunter2secret\nls\n");
    assert_eq!(texts(&parse(&out, &scrubber())), ["ls"]);
}

#[test]
fn nothing_found() {
    assert!(parse("Welcome to the router\n", &scrubber()).is_empty());
}

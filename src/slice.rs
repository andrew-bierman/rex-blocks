//! Best-effort slicing of one command's output out of a whole-pane capture.
//!
//! `rex capture` has no per-command boundaries (spike finding), so this is a
//! heuristic: find the last line ending in the command, learn the prompt token
//! from that line, and stop at the next line that contains the same token.
//! It is wrong for repeated commands, multi-line commands, wrapped commands and
//! prompts without a stable token. The UI labels the result "heuristic".

pub fn slice_after_command<'a>(capture: &'a str, cmd: &str) -> Option<Vec<&'a str>> {
    let first = cmd.lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    let lines: Vec<&str> = capture.lines().collect();
    let at = lines.iter().rposition(|l| l.trim_end().ends_with(first))?;
    let line = lines[at].trim_end();
    let prefix = line[..line.len() - first.len()].trim_end();
    let token = prefix.split_whitespace().last();
    let mut out: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| match token {
            Some(t) => !l.split_whitespace().any(|w| w == t),
            None => true,
        })
        .copied()
        .collect();
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: &str = "~/a $ echo hi\nhi\n~/a $ seq 1 3\n1\n2\n3\n~/a $ false\n~/a $ ";

    #[test]
    fn slices_up_to_next_prompt() {
        assert_eq!(
            slice_after_command(CAP, "seq 1 3").unwrap(),
            ["1", "2", "3"]
        );
        assert_eq!(slice_after_command(CAP, "echo hi").unwrap(), ["hi"]);
        assert!(slice_after_command(CAP, "false").unwrap().is_empty());
    }

    #[test]
    fn takes_the_last_occurrence() {
        let cap = "$ ls\nold\n$ ls\nnew\n$ ";
        assert_eq!(slice_after_command(cap, "ls").unwrap(), ["new"]);
    }

    #[test]
    fn missing_command_is_none() {
        assert!(slice_after_command(CAP, "nope").is_none());
        assert!(slice_after_command(CAP, "  ").is_none());
    }

    #[test]
    fn no_prompt_token_takes_the_rest() {
        assert_eq!(
            slice_after_command("ls\na\nb\n\n", "ls").unwrap(),
            ["a", "b"]
        );
    }
}

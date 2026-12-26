//! Best-effort slicing of one command's output out of a whole-pane capture.
//!
//! `rex capture` has no per-command boundaries, so this is a
//! heuristic: find the last line ending in the command, learn the prompt token
//! from that line, and stop at the next line that contains the same token.
//! The upper line of a two-line prompt is dropped from the end of the output when
//! every prompt in the capture has that same line above it.
//! It is wrong for repeated commands, multi-line commands, wrapped commands and
//! prompts without a stable token. The UI labels the result "heuristic".

/// Result of a successful slice.
#[derive(Debug, PartialEq, Eq)]
pub struct Slice<'a> {
    pub lines: Vec<&'a str>,
    /// More than one prompt line ended in this command; the last was used.
    pub repeated: bool,
}

/// A prompt ends in a symbol word (`$`, `%`, `#`, `>`, `❯`, `✗`, or `~/a$`), not
/// in a plain word. The symbol can change with the last exit status, so it is
/// not learned from one line.
pub fn prompt_symbol(word: &str) -> bool {
    word.chars()
        .last()
        .is_some_and(|c| !c.is_alphanumeric() && !"/._-~,;:".contains(c))
}

/// The prompt symbol if `l` is a prompt line ending in `first`.
fn symbol_of<'a>(l: &'a str, first: &str) -> Option<&'a str> {
    l.trim_end()
        .strip_suffix(first)
        .and_then(|prefix| {
            (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
                .then(|| prefix.split_whitespace().last())
                .flatten()
        })
        .filter(|w| prompt_symbol(w))
}

/// Output of `cmd` from a `rex capture --format text` of the pane. A line only
/// counts as the command's line when it looks like a prompt: a non-empty prefix
/// whose last word is a prompt symbol. So an output line such as `tools` is
/// never taken for `ls`, and a capture with no prompt gives `None`. Output ends
/// at the next line containing one of the prompt symbols seen.
pub fn slice_after_command<'a>(capture: &'a str, cmd: &str) -> Option<Slice<'a>> {
    let first = cmd.lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    let lines: Vec<&str> = capture.lines().collect();
    let symbol_of = |l: &'a str| symbol_of(l, first);
    let hits: Vec<usize> = (0..lines.len())
        .filter(|&i| symbol_of(lines[i]).is_some())
        .collect();
    let at = *hits.last()?;
    let mut symbols: Vec<&str> = hits.iter().filter_map(|&i| symbol_of(lines[i])).collect();
    // The live prompt (last line) may carry a different symbol, e.g. after a failure.
    // While the command still runs, that line is its output: only take a symbol a shell
    // prompt ends in, or `}` there would cut the output at the first `}`.
    if let Some(last) = lines.iter().rev().find(|l| !l.trim().is_empty())
        && crate::rex::looks_like_empty_prompt(last)
        && let Some(w) = last.split_whitespace().last()
    {
        symbols.push(w);
    }
    let is_prompt = |l: &str| l.split_whitespace().any(|w| symbols.contains(&w));
    let mut out: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|l| !is_prompt(l))
        .copied()
        .collect();
    let trim = |out: &mut Vec<&str>| {
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
    };
    // Only when it is above every prompt: after running `echo hi` twice, `hi` is above
    // the second prompt too, and is output.
    if let Some(&upper) = at.checked_sub(1).and_then(|i| lines.get(i))
        && !upper.trim().is_empty()
        && at + 1 + out.len() < lines.len()
        && out.last() == Some(&upper)
        && (0..lines.len())
            .filter(|&i| is_prompt(lines[i]))
            .all(|i| i > 0 && lines[i - 1] == upper)
    {
        out.pop();
    }
    trim(&mut out);
    Some(Slice {
        lines: out,
        repeated: hits.len() > 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: &str = "~/a $ echo hi\nhi\n~/a $ seq 1 3\n1\n2\n3\n~/a $ false\n~/a $ ";

    fn lines(cap: &'static str, cmd: &str) -> Vec<&'static str> {
        slice_after_command(cap, cmd).unwrap().lines
    }

    #[test]
    fn slices_up_to_next_prompt() {
        assert_eq!(lines(CAP, "seq 1 3"), ["1", "2", "3"]);
        assert_eq!(lines(CAP, "echo hi"), ["hi"]);
        assert!(lines(CAP, "false").is_empty());
    }

    #[test]
    fn takes_the_last_occurrence_and_says_it_was_repeated() {
        let cap = "$ ls\nold\n$ ls\nnew\n$ ";
        let s = slice_after_command(cap, "ls").unwrap();
        assert_eq!(s.lines, ["new"]);
        assert!(s.repeated);
        assert!(!slice_after_command(CAP, "echo hi").unwrap().repeated);
    }

    #[test]
    fn output_line_that_ends_like_the_command_is_not_a_prompt() {
        // `ls` printed a file called "tools"; that line must not match `ls`.
        let cap = "$ ls\ntools\nsrc\n$ ";
        assert_eq!(lines(cap, "ls"), ["tools", "src"]);
        // ...and a bare output line equal to the command is not a prompt either.
        let cap = "$ echo ls\nls\n$ ";
        assert!(slice_after_command(cap, "ls").is_none());
    }

    #[test]
    fn the_upper_line_of_a_two_line_prompt_is_not_output() {
        let cap = "~/a main\n❯ echo hi\nhi\n\n~/a main\n❯ ";
        assert_eq!(lines(cap, "echo hi"), ["hi"]);
        let cap = "~/a main\n❯ false\n~/a main\n❯ ";
        assert!(lines(cap, "false").is_empty());
        // Repeated output above a one-line prompt looks the same, except at the first one.
        let cap = "$ echo hi\nhi\n$ echo hi\nhi\n$ ";
        assert_eq!(lines(cap, "echo hi"), ["hi"]);
    }

    #[test]
    fn missing_or_unlearnable_is_none() {
        assert!(slice_after_command(CAP, "nope").is_none());
        assert!(slice_after_command(CAP, "  ").is_none());
        // no prompt on screen at all: nothing to anchor on
        assert!(slice_after_command("ls\na\nb\n\n", "ls").is_none());
    }

    #[test]
    fn live_prompt_with_the_command_still_typed_is_handled() {
        let cap = "~/a $ echo hi\nhi\n~/a $ echo hi";
        assert!(
            slice_after_command(cap, "echo hi")
                .unwrap()
                .lines
                .is_empty()
        );
    }

    #[test]
    fn output_of_a_running_program_does_not_teach_a_prompt_symbol() {
        // The command is still running, so the last line is its own output, not a prompt.
        for end in ["}", "]", ")", "|", "=", "a ->  50%"] {
            let cap = format!("$ tail -f log\nx = {end}\nmore\n{end}");
            assert_eq!(
                slice_after_command(&cap, "tail -f log").unwrap().lines,
                [&format!("x = {end}"), "more", end],
                "{end}"
            );
        }
        // A live prompt whose symbol changed still ends the output.
        let cap = "~/a $ false\nno\n~/a ✗ ";
        assert_eq!(lines(cap, "false"), ["no"]);
    }

    #[test]
    fn real_rex_capture_fixture() {
        let cap = include_str!("../fixtures/capture-real.txt");
        assert_eq!(
            slice_after_command(cap, "echo smoke-live").unwrap().lines,
            ["smoke-live"]
        );
        assert_eq!(
            slice_after_command(cap, "seq 1 3").unwrap().lines,
            ["1", "2", "3"]
        );
    }

    #[test]
    fn wrapped_command_is_not_found() {
        // a command wrapped over two screen lines never ends the first line with the full text
        let cap = "$ echo aaaaaaaaaa\nbbbbbbbbbb\naaaaaaaaaa bbbbbbbbbb\n$ ";
        assert!(slice_after_command(cap, "echo aaaaaaaaaa bbbbbbbbbb").is_none());
    }
}

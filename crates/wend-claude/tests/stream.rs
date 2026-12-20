//! The parser against two runs of Claude Code that were recorded: a reply, and a reply after a
//! tool was used. The files are the output as it came, apart from what is the machine's own.

#[cfg(test)]
mod tests {
    use wend_claude::Claude;
    use wend_harness::{Driver, Event, Exit, Usage};

    /// Gives the parser the recording in pieces of `size` bytes and returns every event.
    fn events(recording: &str, size: usize) -> Vec<Event> {
        let mut parser = Claude::default().parser();
        let mut all = Vec::new();
        let mut events = Vec::new();
        for piece in recording.as_bytes().chunks(size) {
            parser.feed(piece, &mut events);
            all.append(&mut events);
        }
        parser.finish(Exit::Code(0), b"", &mut events);
        all.extend(events);
        all
    }

    const REPLY: &str = include_str!("fixtures/reply.jsonl");
    const TOOL: &str = include_str!("fixtures/tool.jsonl");

    #[test]
    fn a_reply_streams_its_text_and_finishes_with_all_of_it() {
        let events = events(REPLY, REPLY.len());

        assert!(
            matches!(events.first(), Some(Event::Started { .. })),
            "it starts first"
        );
        let streamed: String = events
            .iter()
            .filter_map(|event| {
                if let Event::Text(text) = event {
                    Some(&**text)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(streamed, "hello from claude");
        assert_eq!(
            events.last(),
            Some(&Event::Finished {
                reply: "hello from claude".into()
            }),
            "the result is the last thing and holds the whole reply"
        );
    }

    #[test]
    fn a_tool_use_and_its_result_share_an_id() {
        let events = events(TOOL, TOOL.len());

        let id = "toolu_01PSAhVD733XNe6bs1cAsDmu";
        assert!(
            events.contains(&Event::Tool {
                id: id.into(),
                name: "Read".into(),
                input: r#"{"file_path":"/work/note.txt"}"#.into(),
            }),
            "the tool and what it was given"
        );
        assert!(
            events.contains(&Event::ToolResult {
                id: id.into(),
                output: "1\talpha beta\n2\t".into(),
                is_error: false,
            }),
            "what it gave back, named by the same id"
        );
    }

    #[test]
    fn the_result_says_what_the_run_used_before_it_finishes() {
        let events = events(TOOL, TOOL.len());

        assert_eq!(
            events[events.len() - 2],
            Event::Usage(Usage {
                input_tokens: 4 + 2467 + 5751,
                output_tokens: 96,
                cost_micros: Some(599),
            }),
            "input counts what was cached, and 0.00059931 dollars is 599 millionths"
        );
        assert!(matches!(events.last(), Some(Event::Finished { .. })));
    }

    #[test]
    fn reasoning_is_its_own_event() {
        let mut parser = Claude::default().parser();
        let mut events = Vec::new();
        parser.feed(
            br#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}}
"#,
            &mut events,
        );
        assert_eq!(events, [Event::Thinking("hm".into())]);
    }

    #[test]
    fn a_tool_result_may_be_a_list_of_texts_and_an_error() {
        let mut parser = Claude::default().parser();
        let mut events = Vec::new();
        parser.feed(
            br#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"no"},{"type":"text","text":"file"}]}]}}
"#,
            &mut events,
        );
        assert_eq!(
            events,
            [Event::ToolResult {
                id: "t1".into(),
                output: "no\nfile".into(),
                is_error: true
            }]
        );
    }

    #[test]
    fn the_events_do_not_depend_on_how_the_output_was_cut() {
        for recording in [REPLY, TOOL] {
            let whole = events(recording, recording.len());
            for size in [1, 2, 7, 64, 1000] {
                assert_eq!(events(recording, size), whole, "pieces of {size} bytes");
            }
        }
    }

    #[test]
    fn a_run_that_dies_before_its_result_fails_with_what_it_said() {
        let mut parser = Claude::default().parser();
        let mut events = Vec::new();
        parser.feed(b"", &mut events);
        parser.finish(
            Exit::Code(1),
            b"warning\nError: not logged in\n",
            &mut events,
        );

        assert_eq!(
            events,
            [Event::Failed(
                "claude exited with code 1 before it answered: Error: not logged in".into()
            )]
        );
    }

    #[test]
    fn an_error_result_is_a_failure_with_its_text() {
        let mut parser = Claude::default().parser();
        let mut events = Vec::new();
        parser.feed(
            br#"{"type":"result","subtype":"error_max_turns","is_error":true}
    "#,
            &mut events,
        );
        assert_eq!(
            events,
            [Event::Failed("claude ended with error_max_turns".into())]
        );

        parser.finish(Exit::Code(1), b"", &mut events);
        assert!(events.is_empty(), "a result already said how it ended");
    }

    #[test]
    fn lines_that_are_not_messages_are_skipped() {
        let mut parser = Claude::default().parser();
        let mut events = Vec::new();
        parser.feed(
            b"not json\n{\"type\":\"something_new\",\"x\":1}\n[1]\n",
            &mut events,
        );
        assert_eq!(events, [], "nothing in it is a message");
    }
}

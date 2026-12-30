//! Query graphics capabilities while this thread has exclusive access to stdin.

use std::io::{self, IsTerminal, Write};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use ratatui_image::picker::cap_parser::{Parser, QueryStdioOptions, Response};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

use super::{Detection, GraphicsSupport, Picker, ProtocolType, cell_size, protocol_from_env};

fn readable(input: &impl AsFd, timeout: Duration) -> io::Result<bool> {
    let deadline = (!timeout.is_zero()).then(|| Instant::now() + timeout);
    loop {
        let mut fds = [PollFd::new(input, PollFlags::IN)];
        let remaining = deadline
            .map(|end| end.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::ZERO);
        let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) => return Ok(fds[0].revents().contains(PollFlags::IN)),
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

#[derive(Debug, Default)]
struct Reply {
    protocol: Option<ProtocolType>,
    size: Option<(u16, u16)>,
}

// Picker::from_query_stdio waits up to one second and can leave a reader
// competing with crossterm after timeout. Poll the descriptor ourselves and
// consume exactly through the status reply, leaving subsequent keys queued.
fn query(
    input: &impl AsFd,
    output: &mut impl Write,
    tmux: bool,
    budget: Duration,
) -> io::Result<Reply> {
    if readable(input, Duration::ZERO)? {
        return Ok(Reply::default());
    }
    output.write_all(
        Parser::query(
            tmux,
            QueryStdioOptions {
                text_sizing_protocol: false,
            },
        )
        .as_bytes(),
    )?;
    output.flush()?;
    let start = Instant::now();
    let mut parser = Parser::new();
    let mut reply = Reply::default();
    for _ in 0..4096 {
        let remaining = budget.saturating_sub(start.elapsed());
        if remaining.is_zero() || !readable(input, remaining)? {
            break;
        }
        let mut byte = [0];
        let read = match rustix::io::read(input, &mut byte) {
            Ok(read) => read,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        if read == 0 {
            break;
        }
        for response in parser.push(char::from(byte[0])) {
            match response {
                Response::Kitty => reply.protocol = Some(ProtocolType::Kitty),
                Response::Sixel if reply.protocol.is_none() => {
                    reply.protocol = Some(ProtocolType::Sixel)
                }
                Response::CellSize(Some(cell)) => reply.size = Some(cell),
                Response::Status => return Ok(reply),
                _ => {}
            }
        }
    }
    Ok(reply)
}

pub(super) fn detect(env: &dyn Fn(&str) -> Option<String>) -> Detection {
    let stdin = io::stdin();
    let tmux = env("TERM").is_some_and(|term| term.starts_with("tmux"))
        || env("TERM_PROGRAM").as_deref() == Some("tmux");
    // Constructing the picker also enables tmux passthrough before the query.
    let mut picker = Picker::from_fontsize(cell_size());
    let budget = if crate::osc52::in_ssh_session() {
        Duration::from_millis(150)
    } else {
        Duration::from_millis(35)
    };
    let Reply { protocol, size } =
        if stdin.is_terminal() && crossterm::terminal::is_raw_mode_enabled().unwrap_or(false) {
            query(&stdin, &mut io::stdout().lock(), tmux, budget).unwrap_or_else(|error| {
                tracing::debug!(%error, "terminal graphics query failed");
                Reply::default()
            })
        } else {
            Reply::default()
        };
    if let Some(size) = size
        && picker.font_size() != size
    {
        picker = Picker::from_fontsize(size);
    }
    if picker.protocol_type() == ProtocolType::Halfblocks {
        if let Some(protocol) = protocol {
            picker.set_protocol_type(protocol);
        } else if let Some((protocol, marker)) = protocol_from_env(env) {
            return Detection::forced(protocol, marker);
        } else {
            return Detection::unavailable("no graphics protocol detected");
        }
    }
    Detection {
        support: GraphicsSupport::Pixels(picker.protocol_type()),
        picker: Some(picker),
        detail: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    #[test]
    fn query_stops_at_status_and_leaves_following_keys_for_the_editor() {
        let (mut input, mut peer) = UnixStream::pair().unwrap();
        // Write the simulated response only after the probe checks for typeahead.
        let responder = std::thread::spawn(move || {
            let mut request = [0; 128];
            assert!(peer.read(&mut request).unwrap() > 0);
            peer.write_all(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;4c\x1b[6;22;11t\x1b[0n3")
                .unwrap();
        });
        let result = query(
            &input,
            &mut input.try_clone().unwrap(),
            false,
            Duration::from_secs(1),
        )
        .unwrap();
        responder.join().unwrap();
        assert_eq!(result.protocol, Some(ProtocolType::Kitty));
        assert_eq!(result.size, Some((11, 22)));
        assert!(readable(&input, Duration::ZERO).unwrap());
        let mut key = [0];
        input.read_exact(&mut key).unwrap();
        assert_eq!(key, *b"3");
    }

    #[test]
    fn silent_terminal_releases_input_and_skips_probe_on_typeahead() {
        let (mut input, mut peer) = UnixStream::pair().unwrap();
        let mut output = Vec::new();
        let result = query(&input, &mut output, false, Duration::from_millis(1)).unwrap();
        assert!(result.protocol.is_none());
        assert!(!output.is_empty());
        output.clear();
        peer.write_all(b"4").unwrap();
        query(&input, &mut output, false, Duration::from_millis(1)).unwrap();
        assert!(output.is_empty());
        let mut key = [0];
        input.read_exact(&mut key).unwrap();
        assert_eq!(key, *b"4");
    }
}

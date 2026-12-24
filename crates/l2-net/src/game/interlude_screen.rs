//! Interlude's `ExShowScreenMessage`: a line in the middle of the screen, C4 has nothing like it.

use super::packets::SystemMessageArg;
use crate::wire::{Reader, Result};

pub const EX_SHOW_SCREEN_MESSAGE: u16 = 0x38;

/// The type of a message whose text is a system message with parameters.
const SYSTEM_MESSAGE: i32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenMessage {
    /// The system message to show in place of `text`, with its parameters.
    pub system: Option<(i32, Vec<SystemMessageArg>)>,
    pub text: String,
    /// 1 to 8: top left, top centre, top right, centre left, centre, centre right, bottom centre, bottom right.
    pub position: i32,
    /// 0 is the large text, 1 the small one.
    pub size: i32,
    /// An ornament behind the text.
    pub effect: bool,
    pub time_ms: i32,
    pub fade: bool,
}

pub fn read_ex_show_screen_message(body: &[u8]) -> Result<ScreenMessage> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    let kind = r.read_d()?;
    let id = r.read_d()?;
    let position = r.read_d()?;
    r.read_d()?;
    let size = r.read_d()?;
    // Two colours, which the installed client ignores too.
    r.read_d()?;
    r.read_d()?;
    let effect = r.read_d()? != 0;
    let time_ms = r.read_d()?;
    let fade = r.read_d()? != 0;
    let text = r.read_s()?;
    let system = if kind == SYSTEM_MESSAGE && id >= 0 {
        let mut args = Vec::new();
        while r.remaining() > 0 {
            args.push(SystemMessageArg::Text(r.read_s()?));
        }
        Some((id, args))
    } else {
        None
    };
    Ok(ScreenMessage { system, text, position, size, effect, time_ms, fade })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Writer;

    fn packet(head: [i32; 10], strings: &[&str]) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_c(0xfe);
        w.write_h(EX_SHOW_SCREEN_MESSAGE);
        for v in head {
            w.write_d(v);
        }
        for s in strings {
            w.write_s(s);
        }
        w.into_bytes()
    }

    #[test]
    fn a_text_comes_twice_and_is_read_once() {
        let body = packet([1, -1, 8, 0, 0, 0, 0, 0, 15000, 1], &["Blue 3 : 1 Red", "Blue 3 : 1 Red"]);
        assert_eq!(body[..11], [0xfe, 0x38, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        let message = ScreenMessage { text: "Blue 3 : 1 Red".into(), position: 8, time_ms: 15000, fade: true, ..Default::default() };
        assert_eq!(read_ex_show_screen_message(&body), Ok(message));
    }

    #[test]
    fn a_system_message_has_an_empty_text_and_its_parameters() {
        let body = packet([2, 1521, 2, 0, 1, 0, 0, 1, 4000, 0], &["", "Valakas", "3"]);
        let read = read_ex_show_screen_message(&body).unwrap();
        let args = vec![SystemMessageArg::Text("Valakas".into()), SystemMessageArg::Text("3".into())];
        assert_eq!(read.system, Some((1521, args)));
        assert_eq!((read.text.as_str(), read.position, read.size, read.effect, read.time_ms, read.fade), ("", 2, 1, true, 4000, false));
    }

    #[test]
    fn a_cut_packet_is_an_error() {
        let body = packet([1, -1, 2, 0, 0, 0, 0, 0, 5000, 0], &["Start"]);
        assert!(read_ex_show_screen_message(&body[..body.len() - 1]).is_err());
        assert!(read_ex_show_screen_message(&body[..20]).is_err());
    }
}

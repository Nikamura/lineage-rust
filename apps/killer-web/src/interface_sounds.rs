use crate::audio::{Audio, AudioFrame};
use crate::background::Background;
use crate::world_sound::LATEST_SOUND;
use killer_assets::client::Client;
use killer_platform::deferred_io::Ticket;
use killer_platform::time::Instant;
use std::task::Poll;

/// The sounds of windows and buttons. One whose file is still on its way plays as soon as it is there, unless that takes
/// too long.
#[derive(Default)]
pub struct InterfaceSounds {
    sounds: Background<String, Vec<u8>>,
    waiting: Vec<(String, Instant)>,
}

impl InterfaceSounds {
    pub fn play(&mut self, client: &mut Client, audio: &mut Audio, frame: Option<AudioFrame>, name: &str) {
        if !audio.audible() || frame.is_none() || name.is_empty() || name == "NAME_None" { return; }
        self.waiting.push((name.to_owned(), Instant::now()));
        self.start(client, audio, frame);
    }

    /// Plays what has arrived. To be called once a frame.
    pub fn poll(&mut self, client: &mut Client, audio: &mut Audio, frame: Option<AudioFrame>) {
        self.sounds.poll(|name| read(client, name));
        self.start(client, audio, frame);
    }

    fn start(&mut self, client: &mut Client, audio: &mut Audio, frame: Option<AudioFrame>) {
        let Self { sounds, waiting } = self;
        waiting.retain(|(name, since)| {
            if since.elapsed() > LATEST_SOUND { return false; }
            let Poll::Ready(encoded) = sounds.get(name.as_str(), |name| read(client, name)) else { return true };
            if let Some(encoded) = encoded { audio.interface(encoded.clone(), frame); }
            false
        });
    }
}

fn read(client: &mut Client, name: &str) -> Result<Option<Vec<u8>>, Ticket> {
    let Some((format, encoded)) = client.attempt(|client| client.sound(name))? else { return Ok(None) };
    if !format.eq_ignore_ascii_case("WAV") {
        log::warn!("USound {name}: formato {format} indisponível");
        return Ok(None);
    }
    Ok(Some(encoded))
}

use crate::{DatReader, Error};
use std::collections::HashMap;

/// `optiondata_client-e.dat` of Interlude: what the bonuses of augmented weapons are called. The server names a bonus only by
/// its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionData {
    /// The colour of the Life Stone's result, 1 (yellow) to 4 (red).
    pub quality: u32,
    /// Up to three lines, such as `P. Def. +15.4`.
    pub lines: Vec<String>,
}

pub fn read(body: &[u8]) -> Result<HashMap<u32, OptionData>, Error> {
    let mut reader = DatReader::new(body);
    let count = reader.u32()?;
    (0..count).map(|_| record(&mut reader)).collect()
}

fn record(r: &mut DatReader<'_>) -> Result<(u32, OptionData), Error> {
    let id = r.u32()?;
    let quality = r.u32()?;
    r.u32()?;
    let mut lines = Vec::new();
    for _ in 0..3 {
        // Longer texts have a backslash and an n after every 50 letters, also in the middle of a word.
        let line = r.ascf()?.replace("\\n", "");
        if !line.trim().is_empty() {
            lines.push(line.trim().to_string());
        }
    }
    Ok((id, OptionData { quality, lines }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_bytes(id: u32, quality: u32, texts: [&str; 3]) -> Vec<u8> {
        let mut out: Vec<u8> = [id, quality, 1].iter().flat_map(|value| value.to_le_bytes()).collect();
        for text in texts {
            if text.is_empty() {
                out.push(0);
                continue;
            }
            let len = text.len() + 1;
            out.extend(if len < 0x40 { vec![len as u8] } else { vec![0x40 | (len & 0x3f) as u8, (len >> 6) as u8] });
            out.extend(text.bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn a_bonus_has_a_quality_and_its_lines() {
        let mut body = 2u32.to_le_bytes().to_vec();
        body.extend(record_bytes(1, 1, ["P. Def. +15.4", "", ""]));
        body.extend(record_bytes(14561, 3, ["Active: Teleports the caster to a village. Cannot \\nbe used in th\\ne arena.", "MP +20", ""]));
        let options = read(&body).unwrap();
        assert_eq!(options[&1], OptionData { quality: 1, lines: vec!["P. Def. +15.4".into()] });
        assert_eq!(options[&14561], OptionData { quality: 3, lines: vec!["Active: Teleports the caster to a village. Cannot be used in the arena.".into(), "MP +20".into()] });
        assert!(read(&body[..body.len() - 1]).is_err());
    }
}

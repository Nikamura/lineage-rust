//! Augmenting a weapon with a Life Stone and removing it again ("variation" on the wire, "refine" in the client), which came
//! with Interlude: the packets of L2J Mobius CT0.

use super::interlude_duel::extended;
use super::{OP_EX_PACKET, read_ex_subopcode};
use crate::wire::{Reader, Result};

pub const EX_SHOW_VARIATION_MAKE_WINDOW: u16 = 0x50;
pub const EX_SHOW_VARIATION_CANCEL_WINDOW: u16 = 0x51;
pub const EX_PUT_ITEM_RESULT_FOR_VARIATION_MAKE: u16 = 0x52;
pub const EX_PUT_INTENSIVE_RESULT_FOR_VARIATION_MAKE: u16 = 0x53;
pub const EX_PUT_COMMISSION_RESULT_FOR_VARIATION_MAKE: u16 = 0x54;
pub const EX_VARIATION_RESULT: u16 = 0x55;
pub const EX_PUT_ITEM_RESULT_FOR_VARIATION_CANCEL: u16 = 0x56;
pub const EX_VARIATION_CANCEL_RESULT: u16 = 0x57;

const REQUEST_CONFIRM_TARGET_ITEM: u16 = 0x29;
const REQUEST_CONFIRM_REFINER_ITEM: u16 = 0x2a;
const REQUEST_CONFIRM_GEM_STONE: u16 = 0x2b;
const REQUEST_REFINE: u16 = 0x2c;
const REQUEST_CONFIRM_CANCEL_ITEM: u16 = 0x2d;
const REQUEST_REFINE_CANCEL: u16 = 0x2e;

/// The two bonuses of an augmented weapon, as ids of `optiondata_client-e.dat`. Item lists carry them in one int.
pub fn options(augmentation: i32) -> [u32; 2] {
    let bits = augmentation as u32;
    [bits & 0xffff, bits >> 16]
}

/// What the server says. A step it refuses gets a system message or nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefineEvent {
    ShowMake,
    ShowCancel,
    ItemFits { object_id: i32 },
    /// The Life Stone fits, and augmenting takes this many of these gemstones.
    StoneFits { object_id: i32, gem_item_id: i32, gem_count: i32 },
    GemsFit { object_id: i32, count: i32 },
    /// The ids of the two bonuses, or nothing when the server refused.
    Made { options: Option<[i32; 2]> },
    CancelItemFits { object_id: i32, price: i64 },
    Cancelled { success: bool },
}

/// Every request names all items again: the server keeps nothing between the steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefineRequest {
    ConfirmItem { target: i32 },
    ConfirmStone { target: i32, stone: i32 },
    ConfirmGems { target: i32, stone: i32, gems: i32, count: i32 },
    Make { target: i32, stone: i32, gems: i32, count: i32 },
    ConfirmCancelItem { target: i32 },
    Cancel { target: i32 },
}

impl RefineRequest {
    pub fn to_bytes(self) -> Vec<u8> {
        let build = |sub, ints: &[i32]| {
            let mut w = extended(sub);
            ints.iter().for_each(|value| w.write_d(*value));
            w.into_bytes()
        };
        match self {
            RefineRequest::ConfirmItem { target } => build(REQUEST_CONFIRM_TARGET_ITEM, &[target]),
            RefineRequest::ConfirmStone { target, stone } => build(REQUEST_CONFIRM_REFINER_ITEM, &[target, stone]),
            RefineRequest::ConfirmGems { target, stone, gems, count } => build(REQUEST_CONFIRM_GEM_STONE, &[target, stone, gems, count]),
            RefineRequest::Make { target, stone, gems, count } => build(REQUEST_REFINE, &[target, stone, gems, count]),
            RefineRequest::ConfirmCancelItem { target } => build(REQUEST_CONFIRM_CANCEL_ITEM, &[target]),
            RefineRequest::Cancel { target } => build(REQUEST_REFINE_CANCEL, &[target]),
        }
    }
}

/// `None` for every packet that isn't about augmenting.
pub fn read(body: &[u8]) -> Option<Result<RefineEvent>> {
    if body.first() != Some(&OP_EX_PACKET) {
        return None;
    }
    let sub = read_ex_subopcode(body).ok()?;
    (EX_SHOW_VARIATION_MAKE_WINDOW..=EX_VARIATION_CANCEL_RESULT).contains(&sub).then(|| read_event(sub, body))
}

fn read_event(sub: u16, body: &[u8]) -> Result<RefineEvent> {
    let mut r = Reader::new(body);
    r.read_c()?;
    r.read_h()?;
    Ok(match sub {
        EX_SHOW_VARIATION_MAKE_WINDOW => RefineEvent::ShowMake,
        EX_SHOW_VARIATION_CANCEL_WINDOW => RefineEvent::ShowCancel,
        EX_PUT_ITEM_RESULT_FOR_VARIATION_MAKE => {
            let object_id = r.read_d()?;
            r.read_d()?;
            r.read_d()?;
            RefineEvent::ItemFits { object_id }
        }
        EX_PUT_INTENSIVE_RESULT_FOR_VARIATION_MAKE => {
            let object_id = r.read_d()?;
            r.read_d()?;
            let (gem_item_id, gem_count) = (r.read_d()?, r.read_d()?);
            r.read_d()?;
            RefineEvent::StoneFits { object_id, gem_item_id, gem_count }
        }
        EX_PUT_COMMISSION_RESULT_FOR_VARIATION_MAKE => {
            let object_id = r.read_d()?;
            r.read_d()?;
            let count = r.read_d()?;
            r.read_d()?;
            r.read_d()?;
            RefineEvent::GemsFit { object_id, count }
        }
        EX_VARIATION_RESULT => {
            let options = [r.read_d()?, r.read_d()?];
            RefineEvent::Made { options: (r.read_d()? != 0).then_some(options) }
        }
        EX_PUT_ITEM_RESULT_FOR_VARIATION_CANCEL => {
            r.read_d()?;
            let object_id = r.read_d()?;
            r.read_d()?;
            r.read_d()?;
            let price = r.read_q()?;
            r.read_d()?;
            RefineEvent::CancelItemFits { object_id, price }
        }
        _ => {
            r.read_d()?;
            RefineEvent::Cancelled { success: r.read_d()? != 0 }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(sub: u8, ints: &[i32]) -> Vec<u8> {
        let mut body = vec![0xfe, sub, 0];
        ints.iter().for_each(|value| body.extend_from_slice(&value.to_le_bytes()));
        body
    }

    #[test]
    fn the_windows_open_with_an_empty_packet() {
        assert_eq!(read(&[0xfe, 0x50, 0]), Some(Ok(RefineEvent::ShowMake)));
        assert_eq!(read(&[0xfe, 0x51, 0]), Some(Ok(RefineEvent::ShowCancel)));
    }

    /// `ExPutItemResultForVariationMake`, `ExPutIntensiveResultForVariationMake`, `ExPutCommissionResultForVariationMake`.
    #[test]
    fn every_step_answers_with_the_item_it_was_about() {
        assert_eq!(read(&packet(0x52, &[0x1000_0005, 2500, 1])), Some(Ok(RefineEvent::ItemFits { object_id: 0x1000_0005 })));
        assert_eq!(
            read(&packet(0x53, &[0x1000_0006, 8762, 2131, 25, 1])),
            Some(Ok(RefineEvent::StoneFits { object_id: 0x1000_0006, gem_item_id: 2131, gem_count: 25 }))
        );
        assert_eq!(read(&packet(0x54, &[0x1000_0007, 0, 25, 0, 1])), Some(Ok(RefineEvent::GemsFit { object_id: 0x1000_0007, count: 25 })));
    }

    #[test]
    fn the_result_names_both_bonuses_or_a_refusal() {
        assert_eq!(read(&packet(0x55, &[1234, 16341, 1])), Some(Ok(RefineEvent::Made { options: Some([1234, 16341]) })));
        assert_eq!(read(&packet(0x55, &[0, 0, 0])), Some(Ok(RefineEvent::Made { options: None })));
        assert_eq!(options(16341 << 16 | 1234), [1234, 16341]);
        assert_eq!(options(-1), [0xffff, 0xffff], "no sign gets into the upper half");
    }

    /// `ExPutItemResultForVariationCancel` with its fixed ints, and a price as a long.
    #[test]
    fn removing_names_the_price_and_the_result() {
        let mut body = packet(0x56, &[0x40a9_7712, 0x1000_0005, 0x27, 0x2006]);
        body.extend_from_slice(&480_000i64.to_le_bytes());
        body.extend_from_slice(&[1, 0, 0, 0]);
        assert_eq!(read(&body), Some(Ok(RefineEvent::CancelItemFits { object_id: 0x1000_0005, price: 480_000 })));
        assert_eq!(read(&packet(0x57, &[1, 1])), Some(Ok(RefineEvent::Cancelled { success: true })));
        assert_eq!(read(&packet(0x57, &[1, 0])), Some(Ok(RefineEvent::Cancelled { success: false })));
    }

    #[test]
    fn other_packets_are_left_alone_and_short_ones_reported() {
        assert_eq!(read(&[0xfe, 0x4f, 0]), None);
        assert_eq!(read(&[0xfe, 0x58, 0]), None);
        assert_eq!(read(&[0x50, 0, 0]), None);
        for sub in 0x52..=0x57 {
            assert!(read(&packet(sub, &[1])).is_some_and(|result| result.is_err()), "{sub:#x}");
        }
    }

    #[test]
    fn the_requests_are_what_the_server_reads() {
        assert_eq!(RefineRequest::ConfirmItem { target: 5 }.to_bytes(), [0xd0, 0x29, 0, 5, 0, 0, 0]);
        assert_eq!(RefineRequest::ConfirmStone { target: 5, stone: 6 }.to_bytes(), [0xd0, 0x2a, 0, 5, 0, 0, 0, 6, 0, 0, 0]);
        let four = [5, 0, 0, 0, 6, 0, 0, 0, 7, 0, 0, 0, 25, 0, 0, 0];
        let gems = RefineRequest::ConfirmGems { target: 5, stone: 6, gems: 7, count: 25 }.to_bytes();
        assert_eq!((&gems[..3], &gems[3..]), (&[0xd0, 0x2b, 0][..], &four[..]));
        let make = RefineRequest::Make { target: 5, stone: 6, gems: 7, count: 25 }.to_bytes();
        assert_eq!((&make[..3], &make[3..]), (&[0xd0, 0x2c, 0][..], &four[..]));
        assert_eq!(RefineRequest::ConfirmCancelItem { target: 5 }.to_bytes(), [0xd0, 0x2d, 0, 5, 0, 0, 0]);
        assert_eq!(RefineRequest::Cancel { target: 5 }.to_bytes(), [0xd0, 0x2e, 0, 5, 0, 0, 0]);
    }
}

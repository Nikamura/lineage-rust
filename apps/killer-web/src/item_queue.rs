use crate::items::Items;
use crate::loader::{Shared, try_load_item};
use killer_assets::client::Client;
use killer_platform::deferred_io::{self, Ticket};
use killer_render::renderer::Renderer;
use l2_dat::armorgrp::ItemDrop;

struct Dropped {
    item_id: u32,
    data: ItemDrop,
    sound: String,
    ticket: Ticket,
}

/// Dropped items whose files are being read in the background. An item lies on the ground once they are there.
#[derive(Default)]
pub struct ItemQueue {
    reading: Vec<Dropped>,
}

impl ItemQueue {
    pub fn push(&mut self, item_id: u32, data: ItemDrop, sound: String) {
        self.reading.push(Dropped { item_id, data, sound, ticket: Ticket::default() });
    }

    pub fn poll(&mut self, client: &mut Client, shared: &mut Shared, items: &mut Items, renderer: &mut Renderer) {
        self.reading.retain_mut(|dropped| {
            // The last one of its kind may have been picked up in the meantime.
            if !items.awaits(dropped.item_id) { return false; }
            if !deferred_io::ready(&dropped.ticket) { return true; }
            match try_load_item(client, shared, &dropped.data, &dropped.sound) {
                Ok(asset) => {
                    items.install_asset(dropped.item_id, Ok(asset), renderer, client);
                    false
                }
                Err(missing) => {
                    dropped.ticket = missing;
                    true
                }
            }
        });
        deferred_io::dispatch();
    }
}

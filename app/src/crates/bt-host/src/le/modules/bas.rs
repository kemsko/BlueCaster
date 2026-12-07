//! Standard Bluetooth Battery Service. Separate levels are exposed only when
//! the device identifies the side through the SIG descriptor or LE Audio location.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

use le_audio::defs::{LOCATION_FRONT_LEFT, LOCATION_FRONT_RIGHT};
use tracing::{info, warn};

use super::super::LeDeviceId;
use super::super::core::LeCtx;
use super::super::gatt_client::ATT_ERROR_HCI_DISCONNECT_RECEIVED;
use super::super::module::{LeModule, LeModuleEntry, LeModuleSetup};
use crate::HostEvent;

const UUID_SERVICE_BAS: u16 = 0x180F;
const UUID_BATTERY_LEVEL: u16 = 0x2A19;
const UUID_PRESENTATION_FORMAT: u16 = 0x2904;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Side {
    Left,
    Right,
}

fn presentation_side(bytes: &[u8]) -> Option<Side> {
    match bytes {
        // Format, exponent, unit (two bytes), namespace (1 = Bluetooth SIG),
        // then the namespace description in little-endian order.
        [_, _, _, _, 1, 0x0D, 0x01] => Some(Side::Left),
        [_, _, _, _, 1, 0x0E, 0x01] => Some(Side::Right),
        _ => None,
    }
}

pub struct BasModule {
    events: Sender<HostEvent>,
    enabled: bool,
    levels: BTreeMap<(LeDeviceId, u16), (u8, Option<Side>)>,
}

impl BasModule {
    fn publish(&self, had_sides: bool) {
        let side = |target| self.levels.values().filter(|(_, side)| *side == Some(target)).map(|(v, _)| *v).min();
        let (left, right) = (side(Side::Left), side(Side::Right));
        if left.is_some() || right.is_some() || had_sides {
            let _ = self.events.send(HostEvent::EarbudBattery { left, right });
        }
        if let Some(level) = self.levels.values().map(|(level, _)| *level).min() {
            let _ = self.events.send(HostEvent::Battery(level));
        }
    }

    fn on_level(ctx: &mut LeCtx<'_>, id: LeDeviceId, handle: u16, side: Option<Side>, value: &[u8]) {
        let Some(&percent) = value.first().filter(|&&v| v <= 100) else { return };
        let Some(m) = ctx.module_mut::<BasModule>() else { return };
        if m.levels.insert((id, handle), (percent, side)) != Some((percent, side)) {
            m.publish(false);
        }
    }
}

impl LeModule for BasModule {
    fn name(&self) -> &'static str {
        "BAS"
    }

    fn on_gatt_ready(&mut self, ctx: &mut LeCtx<'_>, dev: LeDeviceId) {
        if !self.enabled {
            return;
        }
        let Some(d) = ctx.device(dev) else { return };
        let chars: Vec<_> = d
            .services
            .iter()
            .filter(|s| s.uuid16 == UUID_SERVICE_BAS)
            .flat_map(|s| &s.chars)
            .filter(|c| c.uuid16 == UUID_BATTERY_LEVEL)
            .cloned()
            .collect();
        let location = match (chars.len(), d.sink_locations) {
            (1, LOCATION_FRONT_LEFT) => Some(Side::Left),
            (1, LOCATION_FRONT_RIGHT) => Some(Side::Right),
            _ => None,
        };
        let con = d.acl;
        for chr in chars {
            let handle = chr.value_handle;
            let Some(start) = handle.checked_add(1) else { continue };
            let end = chr.end_handle;
            let listen = move |ctx: &mut LeCtx<'_>, side| {
                let gatt = ctx.gatt();
                gatt.listen(
                    con,
                    handle,
                    Box::new(move |ctx, value| BasModule::on_level(ctx, dev, handle, side, value)),
                );
                gatt.subscribe(con, &chr, false, None);
                gatt.read(
                    con,
                    handle,
                    Box::new(move |ctx, status, value| {
                        if status == 0 {
                            BasModule::on_level(ctx, dev, handle, side, value);
                        } else if status != ATT_ERROR_HCI_DISCONNECT_RECEIVED {
                            warn!("BAS: reading the Battery Level failed (0x{status:02x})");
                        }
                    }),
                );
            };
            info!("BAS: Battery Level (0x{handle:04x})");
            if start <= end {
                ctx.gatt().read_by_type(
                    con,
                    start,
                    end,
                    UUID_PRESENTATION_FORMAT,
                    Box::new(move |ctx, status, values| {
                        if status != ATT_ERROR_HCI_DISCONNECT_RECEIVED {
                            let side = values.first().and_then(|(_, data)| presentation_side(data)).or(location);
                            listen(ctx, side);
                        }
                    }),
                );
            } else {
                listen(ctx, location);
            }
        }
    }

    fn on_disconnected(&mut self, _ctx: &mut LeCtx<'_>, dev: LeDeviceId, _reason: u8) {
        let had_sides = self.levels.iter().any(|((id, _), (_, side))| *id == dev && side.is_some());
        self.levels.retain(|(id, _), _| *id != dev);
        if had_sides {
            self.publish(true);
        }
    }

    fn on_stack_deinit(&mut self) {
        self.levels.clear();
    }
}

pub fn create(setup: &mut LeModuleSetup) -> LeModuleEntry {
    LeModuleEntry {
        module: Box::new(BasModule { events: setup.events.clone(), enabled: setup.battery, levels: BTreeMap::new() }),
        hooks: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bluetooth_sig_side_identifiers_name_the_batteries() {
        assert_eq!(presentation_side(&[4, 0, 0xad, 0x27, 1, 0x0d, 1]), Some(Side::Left));
        assert_eq!(presentation_side(&[4, 0, 0xad, 0x27, 1, 0x0e, 1]), Some(Side::Right));
        assert_eq!(presentation_side(&[4, 0, 0xad, 0x27, 2, 0x0e, 1]), None);
        assert_eq!(presentation_side(&[4, 0, 0xad, 0x27, 1, 1, 1]), None);
    }
}

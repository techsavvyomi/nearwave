//! mDNS: announce this Mac as a Quick Share receiver, and watch for phones.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};

use super::wire::{self, DeviceKind, SERVICE_TYPE};
use super::{Inner, NearbyDevice};
use crate::server::lock;

pub fn start(inner: &Arc<Inner>, port: u16) -> Result<ServiceDaemon> {
    let daemon = ServiceDaemon::new()?;

    let instance = wire::service_instance_name(&inner.endpoint_id);
    // Our own host name, so we never clash with the Mac's real one.
    let host = format!("nearwave-{}.local.", String::from_utf8_lossy(&inner.endpoint_id).to_lowercase());
    let txt = wire::encode_txt(&wire::endpoint_info(&inner.name, DeviceKind::Laptop));
    let service = ServiceInfo::new(SERVICE_TYPE, &instance, &host, "", port, &[("n", txt.as_str())][..])?.enable_addr_auto();
    daemon.register(service)?;

    let events = daemon.browse(SERVICE_TYPE)?;
    let inner = inner.clone();
    thread::Builder::new().name("quickshare-browse".into()).spawn(move || {
        while let Ok(event) = events.recv() {
            match event {
                ServiceEvent::ServiceResolved(service) => found(&inner, &service),
                ServiceEvent::ServiceRemoved(_, fullname) => {
                    if let Some(id) = endpoint_id(&fullname) {
                        lock(&inner.ui.nearby).retain(|d| d.id != id);
                        lock(&inner.ui.hidden).remove(&id);
                        inner.repaint();
                    }
                }
                _ => {}
            }
        }
    })?;
    Ok(daemon)
}

fn endpoint_id(fullname: &str) -> Option<String> {
    let instance = fullname.split('.').next()?;
    wire::parse_instance_name(instance)
}

fn found(inner: &Arc<Inner>, service: &ResolvedService) {
    let Some(id) = endpoint_id(service.get_fullname()) else { return };
    if id.as_bytes() == inner.endpoint_id {
        return; // ourselves
    }
    let Some(info) = service
        .get_property_val_str("n")
        .and_then(wire::decode_txt)
        .and_then(|bytes| wire::parse_endpoint_info(&bytes))
    else {
        return;
    };

    // Did it appear because it scanned our QR code?
    let qr = lock(&inner.qr).as_ref().map(|s| s.key.clone());
    let qr_match = match (&info.qr_record, &qr) {
        (Some(record), Some(key)) => key.check(record),
        _ => None,
    };
    let Some(name) = info.name.clone().or_else(|| qr_match.clone().flatten()) else {
        // Hidden, and not looking for us.
        if lock(&inner.ui.hidden).insert(id) {
            inner.repaint();
        }
        return;
    };
    lock(&inner.ui.hidden).remove(&id);

    let mut addrs: Vec<SocketAddr> = service
        .get_addresses()
        .iter()
        .map(|ip| ip.to_ip_addr())
        .filter(|ip| !ip.is_loopback())
        .map(|ip| SocketAddr::new(ip, service.get_port()))
        .collect();
    addrs.sort_by_key(|a| matches!(a.ip(), IpAddr::V6(_))); // IPv4 first
    if addrs.is_empty() {
        return;
    }

    let device = NearbyDevice { id: id.clone(), name, kind: info.kind, addrs, via_qr: qr_match.is_some() };
    {
        let mut nearby = lock(&inner.ui.nearby);
        nearby.retain(|d| d.id != id);
        nearby.push(device.clone());
        nearby.sort_by(|a, b| a.name.cmp(&b.name));
    }
    inner.repaint();

    // A phone that scanned our code: send it the waiting files straight away (once).
    if qr_match.is_some() {
        let session = lock(&inner.qr).take();
        if let Some(session) = session {
            inner.start_send(device, session.files, Some(session.key));
        }
    }
}

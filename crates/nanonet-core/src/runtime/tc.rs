//! Encoding for native `netem` and `htb` queueing disciplines.
//!
//! netem's `TCA_OPTIONS` payload starts with a raw `struct tc_netem_qopt`
//! followed by nested `TCA_NETEM_*` attributes. HTB's `TCA_OPTIONS` is a
//! nested attribute set containing `TCA_HTB_INIT` (root qdisc) or
//! `TCA_HTB_PARMS` plus rate tables (class). The wire payloads are built by
//! hand to match the kernel ABI without invoking `tc`.

use crate::config::LinkParams;

const TCA_NETEM_REORDER: u16 = 3;
const TCA_NETEM_CORRUPT: u16 = 4;
const TCA_NETEM_RATE: u16 = 6;
const TCA_NETEM_RATE64: u16 = 8;
const TCA_NETEM_LATENCY64: u16 = 10;
const TCA_NETEM_JITTER64: u16 = 11;

const TCA_HTB_PARMS: u16 = 1;
const TCA_HTB_INIT: u16 = 2;
const TCA_HTB_RTAB: u16 = 3;
const TCA_HTB_CTAB: u16 = 4;
const TCA_HTB_RATE64: u16 = 7;
const TCA_HTB_CEIL64: u16 = 8;

const DEFAULT_LIMIT: u32 = 1000;
const HTB_PROTO_VER: u32 = 3;
const HTB_RATE2QUANTUM: u32 = 10;
const HTB_MTU: u32 = 1600;
const TC_LINKLAYER_ETHERNET: u8 = 1;
const TIME_UNITS_PER_SEC: f64 = 1_000_000.0;

const NETEM_SIZEOF_QOPT: usize = 24;
const NETEM_SIZEOF_CORRUPT: usize = 8;
const NETEM_SIZEOF_RATE: usize = 16;
const HTB_SIZEOF_GLOB: usize = 20;
const HTB_SIZEOF_OPT: usize = 44;

/// Encode a netem `TCA_OPTIONS` payload.
///
/// When `include_rate` is false the netem rate attributes are omitted because
/// an HTB parent class performs the bandwidth shaping.
pub(crate) fn options(params: &LinkParams, include_rate: bool) -> Vec<u8> {
    let mut payload = vec![0u8; NETEM_SIZEOF_QOPT];

    // The legacy fields are left at zero; 64-bit attributes carry the actual
    // delay/jitter so values are not limited by scheduler ticks.
    put_u32(
        &mut payload,
        4,
        params.max_queue_size.unwrap_or(DEFAULT_LIMIT),
    );
    put_u32(&mut payload, 8, params.loss.map(probability).unwrap_or(0));
    put_u32(
        &mut payload,
        16,
        params.duplicate.map(probability).unwrap_or(0),
    );

    if let Some(delay) = params.delay {
        payload.extend(nla(
            TCA_NETEM_LATENCY64,
            &(delay.as_nanos().min(i64::MAX as u128) as i64).to_ne_bytes(),
        ));
    }
    if let Some(jitter) = params.jitter {
        payload.extend(nla(
            TCA_NETEM_JITTER64,
            &(jitter.as_nanos().min(i64::MAX as u128) as i64).to_ne_bytes(),
        ));
    }
    if let Some(reorder) = params.reorder {
        payload.extend(nla(TCA_NETEM_REORDER, &probability_pair(reorder)));
    }
    if let Some(corrupt) = params.corrupt {
        let mut value = vec![0u8; NETEM_SIZEOF_CORRUPT];
        put_u32(&mut value, 0, probability(corrupt));
        payload.extend(nla(TCA_NETEM_CORRUPT, &value));
    }
    if include_rate && let Some(bandwidth_kbps) = params.bandwidth_kbps {
        let bytes_per_second = bandwidth_kbps.saturating_mul(1000) / 8;
        let mut rate = vec![0u8; NETEM_SIZEOF_RATE];
        put_u32(
            &mut rate,
            0,
            u32::try_from(bytes_per_second).unwrap_or(u32::MAX),
        );
        payload.extend(nla(TCA_NETEM_RATE, &rate));
        payload.extend(nla(TCA_NETEM_RATE64, &bytes_per_second.to_ne_bytes()));
    }

    payload
}

/// Encode the nested `TCA_OPTIONS` payload for an HTB root qdisc with default
/// class 1:1.
pub(crate) fn htb_root_options() -> Vec<u8> {
    let mut glob = vec![0u8; HTB_SIZEOF_GLOB];
    put_u32(&mut glob, 0, HTB_PROTO_VER);
    put_u32(&mut glob, 4, HTB_RATE2QUANTUM);
    put_u32(&mut glob, 8, 1); // defcls = 1
    nla(TCA_HTB_INIT, &glob)
}

/// Encode the nested `TCA_OPTIONS` payload for an HTB leaf class at
/// `bandwidth_kbps` (rate == ceil, no borrowing above the configured rate).
pub(crate) fn htb_class_options(bandwidth_kbps: u64) -> Vec<u8> {
    let bytes_per_second = bandwidth_kbps.saturating_mul(1000) / 8;
    let rate32 = u32::try_from(bytes_per_second).unwrap_or(u32::MAX);
    let hz = clock_ticks_per_second().max(1);
    let burst_bytes = bytes_per_second / hz + u64::from(HTB_MTU);
    let tick_in_usec = tick_in_usec();
    let buffer = xmittime(bytes_per_second, burst_bytes, tick_in_usec);
    let cbuffer = buffer;

    let mut ratespec_rate = vec![0u8; 12];
    ratespec_rate[0] = 0; // cell_log
    ratespec_rate[1] = TC_LINKLAYER_ETHERNET;
    ratespec_rate[8..12].copy_from_slice(&rate32.to_ne_bytes());

    let mut opt = vec![0u8; HTB_SIZEOF_OPT];
    opt[0..12].copy_from_slice(&ratespec_rate);
    opt[12..24].copy_from_slice(&ratespec_rate);
    put_u32(&mut opt, 24, buffer);
    put_u32(&mut opt, 28, cbuffer);
    let quantum = bytes_per_second
        .checked_div(u64::from(HTB_RATE2QUANTUM))
        .unwrap_or(0)
        .clamp(u64::from(HTB_MTU), u64::from(u32::MAX)) as u32;
    put_u32(&mut opt, 32, quantum);
    put_u32(&mut opt, 36, 0); // level (output only)
    put_u32(&mut opt, 40, 0); // prio

    let rtab = rate_table(bytes_per_second, tick_in_usec);
    let ctab = rtab.clone();

    let mut payload = Vec::new();
    payload.extend(nla(TCA_HTB_PARMS, &opt));
    payload.extend(nla(TCA_HTB_RTAB, &rtab));
    payload.extend(nla(TCA_HTB_CTAB, &ctab));
    payload.extend(nla(TCA_HTB_RATE64, &bytes_per_second.to_ne_bytes()));
    payload.extend(nla(TCA_HTB_CEIL64, &bytes_per_second.to_ne_bytes()));
    payload
}

fn rate_table(bytes_per_second: u64, tick_in_usec: f64) -> Vec<u8> {
    let mut cell_log = 0u32;
    while (HTB_MTU >> cell_log) > 255 {
        cell_log += 1;
    }
    let mut table = vec![0u8; 256 * 4];
    for index in 0..256u32 {
        let size = u64::from((index + 1) << cell_log);
        let ticks = xmittime(bytes_per_second, size, tick_in_usec);
        put_u32(&mut table, index as usize * 4, ticks);
    }
    table
}

fn xmittime(bytes_per_second: u64, size_bytes: u64, tick_in_usec: f64) -> u32 {
    if bytes_per_second == 0 {
        return u32::MAX;
    }
    let ticks =
        (tick_in_usec * TIME_UNITS_PER_SEC * size_bytes as f64 / bytes_per_second as f64).ceil();
    if ticks >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        ticks as u32
    }
}

fn clock_ticks_per_second() -> u64 {
    // SAFETY: sysconf is thread-safe and takes a constant name.
    let value = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if value > 0 { value as u64 } else { 100 }
}

/// Read the kernel packet scheduler tick conversion from `/proc/net/psched`,
/// mirroring `tc_core_init`. Fall back to the common 64 ns tick (15.625 ticks
/// per microsecond).
fn tick_in_usec() -> f64 {
    let contents = match std::fs::read_to_string("/proc/net/psched") {
        Ok(contents) => contents,
        Err(_) => return 15.625,
    };
    let values: Vec<u32> = contents
        .split_whitespace()
        .filter_map(|token| u32::from_str_radix(token, 16).ok())
        .collect();
    if values.len() < 3 {
        return 15.625;
    }
    let (mut t2us, us2t, clock_res) = (values[0], values[1], values[2]);
    if clock_res == 1_000_000_000 {
        t2us = us2t;
    }
    let clock_factor = f64::from(clock_res) / TIME_UNITS_PER_SEC;
    let tick = f64::from(t2us) / f64::from(us2t) * clock_factor;
    if tick.is_finite() && tick > 0.0 {
        tick
    } else {
        15.625
    }
}

fn probability_pair(percent: f64) -> Vec<u8> {
    let mut value = vec![0u8; 8];
    put_u32(&mut value, 0, probability(percent));
    put_u32(&mut value, 4, 0);
    value
}

fn probability(percent: f64) -> u32 {
    let clamped = percent.clamp(0.0, 100.0);
    (clamped / 100.0 * f64::from(u32::MAX)) as u32
}

pub(crate) fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
}

pub(crate) fn nla(kind: u16, value: &[u8]) -> Vec<u8> {
    let length = 4 + value.len();
    let padded = (length + 3) & !3;
    let mut buffer = vec![0u8; padded];
    buffer[0..2].copy_from_slice(&(length as u16).to_ne_bytes());
    buffer[2..4].copy_from_slice(&kind.to_ne_bytes());
    buffer[4..4 + value.len()].copy_from_slice(value);
    buffer
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn qopt_has_expected_size_and_limit() {
        let payload = options(&LinkParams::default(), true);
        assert_eq!(payload.len(), NETEM_SIZEOF_QOPT);
        assert_eq!(u32::from_ne_bytes(payload[4..8].try_into().unwrap()), 1000);
        let params = LinkParams {
            max_queue_size: Some(77),
            ..LinkParams::default()
        };
        let payload = options(&params, true);
        assert_eq!(u32::from_ne_bytes(payload[4..8].try_into().unwrap()), 77);
    }

    #[test]
    fn delay_is_encoded_as_64_bit_nanoseconds() {
        let params = LinkParams {
            delay: Some(Duration::from_millis(5)),
            jitter: Some(Duration::from_millis(1)),
            ..LinkParams::default()
        };
        let payload = options(&params, true);
        assert!(payload.len() > NETEM_SIZEOF_QOPT);
        assert!(find_nla(&payload, TCA_NETEM_LATENCY64));
        assert!(find_nla(&payload, TCA_NETEM_JITTER64));
    }

    #[test]
    fn duplicate_is_encoded_in_qopt() {
        let params = LinkParams {
            duplicate: Some(50.0),
            ..LinkParams::default()
        };
        let payload = options(&params, true);
        let duplicate = u32::from_ne_bytes(payload[16..20].try_into().unwrap());
        assert!(duplicate > u32::MAX / 2 - 1000);
    }

    #[test]
    fn rate_can_be_omitted_when_htb_shapes_bandwidth() {
        let params = LinkParams {
            bandwidth_kbps: Some(10_000),
            ..LinkParams::default()
        };
        assert!(find_nla(&options(&params, true), TCA_NETEM_RATE));
        assert!(!find_nla(&options(&params, false), TCA_NETEM_RATE));
    }

    #[test]
    fn htb_root_options_contain_init_block() {
        let payload = htb_root_options();
        let init = nested_nla(&payload, TCA_HTB_INIT).expect("TCA_HTB_INIT present");
        assert_eq!(init.len(), HTB_SIZEOF_GLOB);
        assert_eq!(u32::from_ne_bytes(init[0..4].try_into().unwrap()), 3);
        assert_eq!(u32::from_ne_bytes(init[8..12].try_into().unwrap()), 1);
    }

    #[test]
    fn htb_class_options_contain_rate_and_tables() {
        let payload = htb_class_options(10_000);
        assert!(nested_nla(&payload, TCA_HTB_PARMS).is_some());
        assert_eq!(nested_nla(&payload, TCA_HTB_RTAB).unwrap().len(), 1024);
        assert_eq!(nested_nla(&payload, TCA_HTB_CTAB).unwrap().len(), 1024);
        let rate64 = nested_nla(&payload, TCA_HTB_RATE64).unwrap();
        assert_eq!(
            u64::from_ne_bytes(rate64[..8].try_into().unwrap()),
            1_250_000
        );
        let parms = nested_nla(&payload, TCA_HTB_PARMS).unwrap();
        assert_eq!(parms.len(), HTB_SIZEOF_OPT);
        assert_eq!(parms[1], TC_LINKLAYER_ETHERNET);
    }

    #[test]
    fn loss_is_scaled_to_u32() {
        assert_eq!(probability(0.0), 0);
        assert_eq!(probability(100.0), u32::MAX);
        assert!(probability(1.0) > 42_000_000);
    }

    fn find_nla(payload: &[u8], kind: u16) -> bool {
        let mut offset = NETEM_SIZEOF_QOPT;
        while offset + 4 <= payload.len() {
            let length = u16::from_ne_bytes([payload[offset], payload[offset + 1]]) as usize;
            let found = u16::from_ne_bytes([payload[offset + 2], payload[offset + 3]]) & 0x3fff;
            if found == kind {
                return true;
            }
            if length < 4 {
                break;
            }
            offset += (length + 3) & !3;
        }
        false
    }

    fn nested_nla(payload: &[u8], kind: u16) -> Option<&[u8]> {
        let mut offset = 0;
        while offset + 4 <= payload.len() {
            let length = u16::from_ne_bytes([payload[offset], payload[offset + 1]]) as usize;
            let found = u16::from_ne_bytes([payload[offset + 2], payload[offset + 3]]) & 0x3fff;
            if length < 4 || offset + length > payload.len() {
                break;
            }
            if found == kind {
                return Some(&payload[offset + 4..offset + length]);
            }
            offset += (length + 3) & !3;
        }
        None
    }
}

//! T08-188: who joins a big level over a thin line gets in, and then sees what happens now.

use ss2_net::netsim::LinkConfig;
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, Impaired, LoopbackNet,
};

const STEP_US: u64 = 16_667;

fn handshake() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

/// The world of snapshot `n`: bytes that do not shrink, some of which change every time.
fn world(n: u32, size: usize) -> Vec<u8> {
    let noise = |i: u32| (i.wrapping_mul(2_654_435_761) >> 24) as u8;
    let mut bytes: Vec<u8> = (0..size as u32).map(noise).collect();
    for thing in 0..10u32 {
        for k in 0..32u32 {
            let at = (thing * 300 + k) as usize % size;
            bytes[at] = noise(n.wrapping_mul(31).wrapping_add(thing * 7 + k));
        }
    }
    bytes
}

/// Seconds until the first snapshot is there, and from when on the newest is less than 0.4 s old, of a join over a line to the
/// client of `rate` bytes a second with a queue of `queue` bytes that loses `loss` of a thousand packets.
fn join(
    size: usize,
    rate: u64,
    queue: usize,
    loss: u32,
    seconds: u32,
) -> (Option<f32>, Option<f32>) {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let up = LinkConfig {
        latency_us: 50_000,
        loss_ppm: loss * 1000,
        ..LinkConfig::default()
    };
    let down = LinkConfig {
        bandwidth_bytes_per_sec: Some(rate),
        queue_limit_bytes: queue,
        ..up.clone()
    };
    let mut host = HostEndpoint::new(
        Impaired::asymmetric(ht, down, up, 5),
        HostConfig::new(handshake()),
    );
    let config = ClientConfig::new(handshake(), "Sam");
    let mut client = ClientEndpoint::connect(ct, server, config, 0);
    let (mut now, mut first, mut newest, mut calm) = (0, None, 0, None);
    for step in 0..seconds * 60 {
        now += STEP_US;
        host.set_tick(step);
        let _ = host.poll(now);
        for e in client.poll(now) {
            match e {
                ClientEvent::Snapshot { tick, .. } => {
                    newest = tick;
                    first.get_or_insert(step);
                }
                ClientEvent::Event { bytes, .. } => {
                    assert_eq!(bytes, [7; 60], "the game's own only")
                }
                _ => {}
            }
        }
        if first.is_some() && u64::from(step - newest) * STEP_US < 400_000 {
            calm.get_or_insert(step);
        } else {
            calm = None;
        }
        if calm.is_some_and(|since| step - since > 120) {
            break;
        }
        if step % 2 == 0 && host.takes_snapshot(1) {
            host.send_snapshot(1, step, 0, &world(step / 2, size));
        }
        if step % 4 == 0 {
            host.send_event(&[7; 60]);
        }
        host.flush(now);
        client.flush(now);
    }
    let seconds = |step: Option<u32>| step.map(|s| s as f32 / 60.0);
    (seconds(first), seconds(calm))
}

#[test]
fn a_big_level_is_joined_over_a_thin_line() {
    // (size of the world, bytes a second, queue, lost of a thousand, seconds of play, in by, calm by)
    for (size, rate, queue, loss, play, by, calm_by) in [
        (40_000, 30_000, 20_000, 0, 8, 3.5, 6.0),
        (100_000, 60_000, 64_000, 0, 8, 4.0, 6.5),
        (100_000, 125_000, 64_000, 20, 8, 5.0, 7.5),
        // Longer under way than a client takes a snapshot to be ahead (10 s).
        (150_000, 15_000, 64_000, 0, 20, 15.0, 17.0),
    ] {
        let (first, calm) = join(size, rate, queue, loss, play);
        let words = format!("{size} B, {rate} B/s, queue {queue}, loss {loss}: {first:?} {calm:?}");
        println!("{words}");
        assert!(first.is_some_and(|s| s < by), "{words}");
        assert!(calm.is_some_and(|s| s < calm_by), "{words}");
    }
}

/// The table behind T08-188. It takes minutes.
#[test]
#[ignore = "a measurement; run it by name"]
fn how_long_a_join_takes() {
    for size in [9_000, 20_000, 40_000, 100_000, 300_000] {
        for rate in [15_000, 30_000, 60_000] {
            for queue in [20_000, 64_000, 1_000_000] {
                let (first, calm) = join(size, rate, queue, 0, 60);
                println!(
                    "world {size:6} rate {rate:5} queue {queue:7}: in {first:?} s (the line needs {:.1}), calm from {calm:?} s",
                    size as f32 / rate as f32
                );
            }
        }
    }
}

#[test]
#[ignore = "a measurement; run it by name"]
fn how_long_a_join_takes_over_a_bad_line() {
    for size in [25_000, 40_000, 100_000, 300_000] {
        for loss in [20, 80, 150, 300] {
            let (first, calm) = join(size, 1_000_000, 200_000, loss, 20);
            println!("world {size:6} loss {loss:3}: in {first:?} s, calm from {calm:?} s");
        }
    }
}

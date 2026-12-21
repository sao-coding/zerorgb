//! Integration tests for `plugins/lianli-universal-screen`: capability declaration,
//! background JPEG (`0x65`), transparent PNG overlay (`0x66`), H.264 chunk streaming (`0x79`)
//! with QueryBlock (`0x7A`), and clean fallback to full-frame JPEG (`display_frame`).

use cbc::cipher::{block_padding::NoPadding, BlockModeDecrypt, KeyIvInit};
use std::path::{Path, PathBuf};
use zerorgb_core::display::{EncodedImage, ImageFormat};
use zerorgb_core::transport::{TransportHandle, TransportInfo, UsbBackend};
use zerorgb_core::{DeviceDriver, DriverFactory, OpenedEndpoint};
use zerorgb_plugin_host::PluginFactory;
use zerorgb_transport::{VirtualUsbBackend, VirtualUsbHandle, VirtualUsbSpec};

const KEY: &[u8; 8] = b"slv3tuzx";

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/lianli-universal-screen")
}

fn setup(reply: Vec<u8>) -> (Box<dyn DeviceDriver>, VirtualUsbHandle) {
    let backend = VirtualUsbBackend::new();
    let spec = VirtualUsbSpec::new("main", 0x1CBE, 0xA088)
        .with_serial("6640972664a28700")
        .with_port_chain(&[14, 3, 2]);
    let handle = backend.add_device(spec);
    handle.respond_to(0x01, &[], 0x81, reply);

    let factory = PluginFactory::from_dir(&plugin_dir()).expect("plugin loads");
    let all: Vec<TransportInfo> = backend
        .enumerate()
        .unwrap()
        .into_iter()
        .map(TransportInfo::Usb)
        .collect();
    let primary = all.iter().find(|i| factory.matches(i)).expect("matches");
    let plan = factory.plan(primary, &all).expect("plan");
    let opened = plan
        .endpoints
        .into_iter()
        .map(|ep| {
            let TransportInfo::Usb(u) = &ep.info else {
                panic!("usb");
            };
            OpenedEndpoint {
                role: ep.role,
                info: ep.info.clone(),
                handle: TransportHandle::Usb(backend.open(u, ep.usb_interface).unwrap()),
            }
        })
        .collect();
    let driver = factory.create(opened, &Default::default()).unwrap();
    (driver, handle)
}

fn decrypt_cmd(packet: &[u8]) -> (u8, Vec<u8>) {
    assert!(packet.len() >= 512);
    assert_eq!(packet[510], 0xA1);
    assert_eq!(packet[511], 0x1A);
    let mut buf = packet[..504].to_vec();
    let plain = cbc::Decryptor::<des::Des>::new_from_slices(KEY, KEY)
        .unwrap()
        .decrypt_padded::<NoPadding>(&mut buf)
        .unwrap();
    (plain[0], plain[8..32].to_vec())
}

#[test]
fn universal_screen_declares_two_layer_capability_and_streams_layers() {
    let (mut driver, handle) = setup(vec![0, 0, 0, 0, 0, 0, 0, 0, 2]);
    let disp = &driver.info().displays[0];
    assert_eq!(disp.id, "lcd");
    assert_eq!((disp.width, disp.height), (480, 1920));
    let cap = disp.layers.as_ref().expect("layers capability");
    assert_eq!(cap.overlay_max_fps, 10);
    assert_eq!(cap.overlay_max_bytes, Some(1_048_576));
    assert!(cap.h264);
    assert_eq!(cap.h264_chunk_bytes, Some(202_752));
    assert_eq!(cap.h264_poll_ms, Some(50));
    assert!(cap.default_enabled);

    let init_writes = handle.writes(0x01).len();
    assert!(init_writes >= 6, "init + clear overlay");

    // 1. Static JPEG background + PNG overlay.
    let fake_jpeg = EncodedImage {
        format: ImageFormat::Jpeg,
        width: 480,
        height: 1920,
        data: vec![0xFF, 0xD8, 0xFF, 0xD9],
    };
    driver.display_background_frame("lcd", &fake_jpeg).unwrap();
    let fake_png = b"\x89PNG\r\n\x1a\nfake";
    driver.display_overlay_png("lcd", fake_png).unwrap();

    let writes = handle.writes(0x01);
    let (cmd_bg, params_bg) = decrypt_cmd(&writes[init_writes]);
    assert_eq!(cmd_bg, 0x65);
    assert_eq!(
        &params_bg[..4],
        &(fake_jpeg.data.len() as u32).to_be_bytes()
    );
    let (cmd_ov, params_ov) = decrypt_cmd(&writes[init_writes + 1]);
    assert_eq!(cmd_ov, 0x66);
    assert_eq!(&params_ov[..4], &(fake_png.len() as u32).to_be_bytes());

    // 2. H.264 stream + QueryBlock + fallback to full-frame display_frame.
    let before_h264 = handle.writes(0x01).len();
    driver.start_display_h264("lcd", 24).unwrap();
    let ready = driver
        .push_display_h264_chunk("lcd", &[0, 0, 0, 1, 0x67], true)
        .unwrap();
    assert!(ready);
    assert!(driver.query_display_h264_buffer("lcd").unwrap());

    let writes = handle.writes(0x01);
    let cmds: Vec<u8> = writes[before_h264..]
        .iter()
        .map(|p| decrypt_cmd(p).0)
        .collect();
    assert_eq!(cmds, vec![0x0F, 0x11, 0x79, 0x7A]);
    assert_eq!(decrypt_cmd(&writes[before_h264]).1[0], 24);
    let (cmd_h264, params_h264) = decrypt_cmd(&writes[before_h264 + 2]);
    assert_eq!(cmd_h264, 0x79);
    assert_eq!(&params_h264[..10], &[0, 0, 0, 5, 1, 1, 0, 0, 0, 0]);

    // Falling back to full-frame display_frame stops H.264 (0x7B, 0x0F=120), clears overlay (0x66), then pushes JPEG (0x65).
    let before_fb = handle.writes(0x01).len();
    driver.display_frame("lcd", &fake_jpeg).unwrap();
    let writes = handle.writes(0x01);
    let fb_cmds: Vec<u8> = writes[before_fb..]
        .iter()
        .map(|p| decrypt_cmd(p).0)
        .collect();
    assert_eq!(fb_cmds, vec![0x7B, 0x0F, 0x66, 0x65]);

    // 3. Hysteresis: level 3 is still accepted on push (<= BUSY_LEVEL 3) but not yet drained on query (> READY_LEVEL 2).
    let (mut mid_driver, _) = setup(vec![0, 0, 0, 0, 0, 0, 0, 0, 3]);
    mid_driver.start_display_h264("lcd", 30).unwrap();
    assert!(mid_driver
        .push_display_h264_chunk("lcd", &[0, 0, 0, 1, 0x67], false)
        .unwrap());
    assert!(!mid_driver.query_display_h264_buffer("lcd").unwrap());

    // 4. Buffer level > 3 signals busy (false) from both push and query.
    let (mut busy_driver, _) = setup(vec![0, 0, 0, 0, 0, 0, 0, 0, 4]);
    busy_driver.start_display_h264("lcd", 30).unwrap();
    assert!(!busy_driver
        .push_display_h264_chunk("lcd", &[0, 0, 0, 1, 0x67], false)
        .unwrap());
    assert!(!busy_driver.query_display_h264_buffer("lcd").unwrap());
}

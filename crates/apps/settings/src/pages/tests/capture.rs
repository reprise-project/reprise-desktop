use super::*;
use crate::capturepage::{self as cap, ProbeState};
use repriseconf::recording::{AudioCodec, Codec, Probed};
use repriseconf::remote::EncoderChoice;

fn greyed(f: &Form, id: &str) -> Vec<bool> {
    match &f.item(id).unwrap_or_else(|| panic!("{id}")).control {
        Control::Combo(c) => c.items.iter().map(|i| i.greyed).collect(),
        _ => panic!("{id} is a combo"),
    }
}

fn probed() -> Probed {
    Probed {
        video: vec![
            (Codec::H264, EncoderChoice::Vaapi),
            (Codec::H264, EncoderChoice::Software),
            (Codec::H265, EncoderChoice::Software),
        ],
        audio: vec![AudioCodec::Aac, AudioCodec::Opus],
    }
}

fn status_line(page: &Form) -> String {
    match &page.item(cap::STATUS).unwrap().control {
        Control::Label { text, .. } => text.clone(),
        c => panic!("the status is a label, not {c:?}"),
    }
}

fn capture(s: &PropSheet) -> &Form {
    &s.pages[Page::ScreenCapture.index()]
}

#[test]
fn the_moved_check_boxes_live_on_screen_capture() {
    assert_moved(cap::SAVE, Page::Advanced, Page::ScreenCapture);
    assert_moved(cap::RECORD_SOUND, Page::Sound, Page::ScreenCapture);
    let s = built();
    assert!(s.pages[Page::Advanced.index()].item(cap::SAVE).is_none());
    assert!(
        s.pages[Page::Sound.index()]
            .item(cap::RECORD_SOUND)
            .is_none()
    );
    assert_eq!(Page::ScreenCapture.slug(), "screen-capture");
    let mut keys = keys_on(&s, Page::ScreenCapture);
    keys.sort();
    assert_eq!(
        keys,
        [
            "recording.audio_bitrate",
            "recording.audio_codec",
            "recording.audio_vbr",
            "recording.bitrate",
            "recording.codec",
            "recording.encoder",
            "recording.flac_compression",
            "recording.frame_rate",
            "recording.keyframe_interval",
            "recording.quality",
            "recording.rate",
            "screenshot.delay",
            "screenshot.format",
            "screenshot.jpg_quality",
            "screenshot.jxl_effort",
            "screenshot.jxl_lossless",
            "screenshot.jxl_quality",
            "screenshot.png_compression",
            "screenshot.record_microphone",
            "screenshot.record_sound",
            "screenshot.save",
            "screenshot.screen",
        ],
        "Restore Defaults takes the rows the page does not show too"
    );
}

#[test]
fn the_drop_downs_of_each_group_end_on_one_edge() {
    let sheet = built();
    let f = capture(&sheet);
    let right = |id: &str| f.item(id).unwrap().rect.right();
    assert_eq!(right(cap::FORMAT), right(cap::PNG_COMPRESSION));
    for id in [cap::ENCODER, cap::RATE, cap::FRAME_RATE, cap::AUDIO_CODEC] {
        assert_eq!(right(id), right(cap::CODEC), "{id}");
    }
}

#[test]
fn the_format_rate_and_audio_rows_swap_their_controls() {
    let mut sheet = built();
    let mut got = Settings::default();
    let p = Page::ScreenCapture;
    let f = capture(&sheet);
    for id in [cap::PNG_COMPRESSION, cap::QUALITY, cap::AUDIO_BITRATE] {
        assert!(f.item(id).is_some(), "{id} shows by default");
    }
    sheet.tabs.open = p.index();
    sheet.focus_control(cap::FORMAT);
    pick(&mut sheet, &mut got, p, cap::FORMAT, 2);
    assert_eq!(got.screenshot_format, "jxl");
    let f = capture(&sheet);
    assert!(f.item(cap::JXL_EFFORT).is_some());
    assert!(f.item(cap::PNG_COMPRESSION).is_none());
    assert_eq!(f.checked(cap::JXL_LOSSLESS), Some(true));
    assert!(!enabled(f, cap::JXL_QUALITY), "lossless takes no quality");
    assert_eq!(
        f.focus().map(|i| f.items[i].id),
        Some(cap::FORMAT),
        "the format combo keeps the keyboard"
    );
    tick(&mut sheet, &mut got, p, cap::JXL_LOSSLESS, false);
    assert!(!got.screenshot_jxl_lossless);
    assert!(enabled(capture(&sheet), cap::JXL_QUALITY));
    pick(&mut sheet, &mut got, p, cap::FORMAT, 1);
    assert!(capture(&sheet).item(cap::JPG_QUALITY).is_some());
    assert!(capture(&sheet).item(cap::JXL_EFFORT).is_none());

    pick(&mut sheet, &mut got, p, cap::RATE, 2);
    assert_eq!(got.recording_rate, "constant");
    let f = capture(&sheet);
    assert!(f.item(cap::BITRATE).is_some() && f.item(cap::QUALITY).is_none());
    assert_eq!(
        rows(&sheet, p, cap::FRAME_RATE).0[0],
        "Screen rate (60 at most)"
    );
    pick(&mut sheet, &mut got, p, cap::RATE, 0);
    assert_eq!(rows(&sheet, p, cap::FRAME_RATE).0[0], "Screen rate");

    pick(&mut sheet, &mut got, p, cap::AUDIO_CODEC, 2);
    assert_eq!(got.recording_audio_codec, "flac");
    let f = capture(&sheet);
    assert!(f.item(cap::FLAC_COMPRESSION).is_some());
    assert!(f.item(cap::AUDIO_BITRATE).is_none() && f.item(cap::AUDIO_VBR).is_none());
}

#[test]
fn the_screen_check_box_picks_the_screen_under_the_pointer() {
    let mut sheet = built();
    let mut got = Settings::default();
    let p = Page::ScreenCapture;
    assert_eq!(got.screenshot_screen, "all");
    assert_eq!(capture(&sheet).checked(cap::SCREEN), Some(false));
    tick(&mut sheet, &mut got, p, cap::SCREEN, true);
    assert_eq!(got.screenshot_screen, "pointer");
    tick(&mut sheet, &mut got, p, cap::SCREEN, false);
    assert_eq!(got.screenshot_screen, "all");
}

#[test]
fn the_sound_rows_grey_with_record_off_and_vbr_needs_opus() {
    let mut sheet = built();
    let mut got = Settings::default();
    let p = Page::ScreenCapture;
    assert!(!got.screenshot_record_sound);
    for id in [
        cap::RECORD_MICROPHONE,
        cap::AUDIO_CODEC,
        cap::AUDIO_BITRATE,
        cap::AUDIO_VBR,
    ] {
        assert!(!enabled(capture(&sheet), id), "{id} greys with no sound");
    }
    tick(&mut sheet, &mut got, p, cap::RECORD_SOUND, true);
    assert!(enabled(capture(&sheet), cap::AUDIO_BITRATE));
    assert!(enabled(capture(&sheet), cap::RECORD_MICROPHONE));
    assert!(
        !got.screenshot_record_microphone,
        "the microphone stays off"
    );
    tick(&mut sheet, &mut got, p, cap::RECORD_MICROPHONE, true);
    assert!(got.screenshot_record_microphone && got.screenshot_record_sound);
    tick(&mut sheet, &mut got, p, cap::RECORD_SOUND, false);
    assert!(
        !enabled(capture(&sheet), cap::RECORD_MICROPHONE),
        "greys again, still ticked"
    );
    assert_eq!(capture(&sheet).checked(cap::RECORD_MICROPHONE), Some(true));
    tick(&mut sheet, &mut got, p, cap::RECORD_SOUND, true);
    assert!(!enabled(capture(&sheet), cap::AUDIO_VBR), "AAC has no VBR");
    pick(&mut sheet, &mut got, p, cap::AUDIO_CODEC, 1);
    assert!(enabled(capture(&sheet), cap::AUDIO_VBR), "Opus has");
}

#[test]
fn the_software_row_names_the_codecs_cpu_encoder() {
    let mut sheet = built();
    let mut got = Settings::default();
    let p = Page::ScreenCapture;
    assert_eq!(rows(&sheet, p, cap::ENCODER).0[4], "Software (x264)");
    pick(&mut sheet, &mut got, p, cap::CODEC, 1);
    assert_eq!(rows(&sheet, p, cap::ENCODER).0[4], "Software (x265)");
    pick(&mut sheet, &mut got, p, cap::CODEC, 2);
    assert_eq!(rows(&sheet, p, cap::ENCODER).0[4], "Software (SVT-AV1)");
    assert_eq!(
        rows(&sheet, Page::RemoteDesktop, "video_encoder").0[4],
        "Software (x264)",
        "Remote Desktop's table stays as it is"
    );
}

#[test]
fn the_probe_greys_what_does_not_work_for_the_codec_shown() {
    let mut sheet = built();
    let s = Settings {
        recording_codec: "h265".into(),
        ..Settings::default()
    };
    write(&mut sheet, &s, &[], &system_layout(None, None));
    let page = &mut sheet.pages[Page::ScreenCapture.index()];
    cap::grey(page, &s, Some(&probed()));
    assert_eq!(greyed(page, cap::CODEC), [false, false, true], "no AV1");
    assert_eq!(
        greyed(page, cap::ENCODER),
        [false, true, true, true, false],
        "Automatic and x265 code H.265"
    );
    assert_eq!(greyed(page, cap::AUDIO_CODEC), [false, false, true]);
    let h264 = Settings::default();
    cap::grey(page, &h264, Some(&probed()));
    assert_eq!(
        greyed(page, cap::ENCODER),
        [false, false, true, true, false]
    );
    cap::grey(page, &h264, None);
    for id in [cap::CODEC, cap::ENCODER, cap::AUDIO_CODEC] {
        assert!(greyed(page, id).iter().all(|g| !g), "{id}: nothing known");
    }
}

#[test]
fn the_status_line_follows_the_probe() {
    let mut sheet = built();
    let av1 = Settings {
        recording_codec: "av1".into(),
        ..Settings::default()
    };
    let page = &mut sheet.pages[Page::ScreenCapture.index()];
    for (state, s, want) in [
        (ProbeState::Unknown, &av1, ""),
        (ProbeState::Checking, &av1, "Checking encoders..."),
        (ProbeState::Failed, &av1, "Encoders could not be checked."),
        (
            ProbeState::Done(probed()),
            &av1,
            "No AV1 encoder works here.",
        ),
        (ProbeState::Done(probed()), &Settings::default(), ""),
    ] {
        cap::show_probe(page, s, &state);
        assert_eq!(status_line(page), want, "{state:?}");
    }
    cap::show_probe(page, &av1, &ProbeState::Failed);
    assert!(
        greyed(page, cap::ENCODER).iter().all(|g| !g),
        "a failed probe greys nothing"
    );
}

#[test]
fn the_status_line_names_sound_that_cannot_be_recorded_and_a_stand_in_encoder() {
    let mut sheet = built();
    let page = &mut sheet.pages[Page::ScreenCapture.index()];
    for (codec, encoder, audio, sound, want) in [
        ("h264", "auto", "flac", true, "FLAC can't be recorded here."),
        ("h264", "auto", "flac", false, ""),
        ("av1", "auto", "flac", true, "No AV1 encoder works here."),
        (
            "h265",
            "nvenc",
            "flac",
            true,
            "FLAC can't be recorded here.",
        ),
        (
            "h265",
            "nvenc",
            "aac",
            true,
            "Software H.265 (NVENC unavailable)",
        ),
        (
            "h264",
            "vulkan",
            "aac",
            false,
            "VA-API H.264 (Vulkan unavailable)",
        ),
        ("h264", "vaapi", "opus", true, ""),
        ("h265", "software", "aac", false, ""),
    ] {
        let s = Settings {
            recording_codec: codec.into(),
            recording_encoder: encoder.into(),
            recording_audio_codec: audio.into(),
            screenshot_record_sound: sound,
            ..Settings::default()
        };
        cap::show_probe(page, &s, &ProbeState::Done(probed()));
        let case = (codec, encoder, audio, sound);
        assert_eq!(status_line(page), want, "{case:?}");
    }
}

#[test]
fn the_screen_capture_page_pins_its_pixels_in_every_look() {
    let row = Rect::new(20, 44, 358, 446);
    let default = with(&Settings::default());
    let s = Settings {
        screenshot_screen: "pointer".into(),
        screenshot_format: "jxl".into(),
        screenshot_jxl_lossless: false,
        recording_rate: "average".into(),
        recording_codec: "h265".into(),
        screenshot_record_sound: true,
        screenshot_record_microphone: true,
        recording_audio_codec: "opus".into(),
        ..Settings::default()
    };
    let mut set = with(&s);
    cap::show_probe(
        &mut set.pages[Page::ScreenCapture.index()],
        &s,
        &ProbeState::Done(probed()),
    );
    let failed = capture_probed(&capture_other(), &ProbeState::Failed);
    let lossless = Settings {
        screenshot_format: "jxl".into(),
        ..Settings::default()
    };
    let checking = capture_probed(&lossless, &ProbeState::Checking);
    let pins = |sheet: &PropSheet| {
        let row = on_sheet(sheet, row);
        let f = capture(sheet);
        [row_pins_at(f, row, 1), row_pins_at(f, row, 2)]
    };
    let rows: Vec<_> = [&default, &set, &failed, &checking]
        .into_iter()
        .flat_map(pins)
        .collect();
    check_rows(
        "capture_rows",
        &[
            "defaults x1",
            "defaults x2",
            "JPEG XL lossy, pointer screen, after a probe x1",
            "JPEG XL lossy, pointer screen, after a probe x2",
            "JPG after a failed probe x1",
            "JPG after a failed probe x2",
            "JPEG XL lossless while checking x1",
            "JPEG XL lossless while checking x2",
        ],
        &rows,
    );
}

#[test]
fn the_record_note_names_the_record_keys_and_the_screen_recorder() {
    let note = |s: &PropSheet| lines(s, Page::ScreenCapture, cap::RECORD_NOTE).join(" ");
    let mut s = built();
    assert_eq!(
        note(&s),
        "To record the screen, press Ctrl+Alt+Shift+R or open Screen Recorder under Accessories in \
         the Start menu."
    );
    show_keys(&mut s, &[Shortcut::new("Super+r", "record-screen", "")]);
    assert_eq!(
        note(&s),
        "To record the screen, press Super+R or open Screen Recorder under Accessories in the \
         Start menu."
    );
    show_keys(&mut s, &[]);
    assert_eq!(
        note(&s),
        "To record the screen, open Screen Recorder under Accessories in the Start menu."
    );
}

#[test]
fn a_resize_drops_the_record_note_with_the_foot_and_brings_it_back() {
    let full = cap::page(&Settings::default(), Area::MIN);
    let short = Area {
        foot: 20,
        ..Area::MIN
    };
    let short = cap::page(&Settings::default(), short);
    let mut page = full.clone();
    cap::follow_foot(&mut page, &short);
    assert!(page.item(cap::RECORD_NOTE).is_none(), "a cut foot drops it");
    cap::follow_foot(&mut page, &full);
    assert!(page.item(cap::RECORD_NOTE).is_some(), "a whole foot has it");
}

#[test]
fn two_record_keys_join_as_a_list_in_both_wordings() {
    let two = [
        Shortcut::new("Ctrl+Shift+Alt+r", "record-screen", ""),
        Shortcut::new("Super+Shift+r", "record-screen", ""),
    ];
    assert_eq!(
        cap::record_note(&two),
        (
            "To record the screen, press Ctrl+Alt+Shift+R and Super+Shift+R or open Screen \
             Recorder under Accessories in the Start menu."
                .to_string(),
            Some(
                "Ctrl+Alt+Shift+R and Super+Shift+R or Screen Recorder under Accessories \
                 records the screen."
                    .to_string()
            )
        )
    );
}

#[test]
fn the_screen_switch_writes_values_the_config_parses() {
    use crate::pages::bind::Bind;
    use repriseconf::config::ShotScreen;
    let (on, off) = binds()
        .iter()
        .find_map(|b| match b {
            Bind::Switch(cap::SCREEN, _, on, off) => Some((*on, *off)),
            _ => None,
        })
        .expect("the screen row is a switch");
    assert_eq!(on.parse::<ShotScreen>(), Ok(ShotScreen::Pointer));
    assert_eq!(off.parse::<ShotScreen>(), Ok(ShotScreen::All));
}

use super::*;
use crate::theme::Color;

pub const OLIVE: Scheme = Scheme {
    name: "olive",
    system: System {
        active_title: Color::rgb(0x68, 0x7B, 0x4F),
        gradient_active_title: Color::rgb(0xC2, 0xD1, 0x9F),
        inactive_title: Color::rgb(0xD1, 0xD5, 0xB8),
        gradient_inactive_title: Color::rgb(0xD1, 0xD5, 0xB8),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        button_face: Color::rgb(0xEB, 0xEA, 0xD7),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xF0, 0xF0, 0xE1),
        button_shadow: Color::rgb(0xAA, 0xA7, 0x96),
        button_dk_shadow: Color::rgb(0x6E, 0x6D, 0x62),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x9A, 0xA8, 0xBB),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0x6C, 0x7A, 0x54),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xAA, 0xA7, 0x96),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFD, 0xFF, 0xE0),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0x6C, 0x7A, 0x54),
        menu_bar: Color::rgb(0xEB, 0xEA, 0xD7),
        hot_light: Color::rgb(0x06, 0x00, 0x7C),
        menu_band: Color::rgb(0x4B, 0x5A, 0x2A),
        gradient_menu_band: Color::rgb(0x6F, 0x86, 0x4E),
        menu_band_top: Color::rgb(0x1F, 0x26, 0x10),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xFF, 0xFF, 0xFF),
        title_shadow: Color::rgb(0x3D, 0x3F, 0x0A),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x40, 0x4A, 0x10),
        bar_text: Color::rgb(0x3D, 0x3F, 0x0A),
        task_normal: Color::rgb(0x3D, 0x3F, 0x0A),
        task_hot: Color::rgb(0x3D, 0x3F, 0x0A),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0x9E, 0x9F, 0x8F),
        group_label: Color::rgb(0x95, 0x59, 0x0A),
        calendar_letters: Color::rgb(0x3D, 0x4A, 0x26),
        toolbar_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        toolbar_disabled: Color::rgb(0xAA, 0xA7, 0x96),
        toolbar_drop_disabled: Color::rgb(0xC7, 0xC7, 0xC0),
        rebar_label: Color::rgb(0x7C, 0x7A, 0x71),
        task_title: Color::rgb(0x51, 0x63, 0x2C),
        task_title_hot: Color::rgb(0x69, 0x8E, 0x1C),
        task_link: Color::rgb(0x51, 0x63, 0x2C),
        task_link_hot: Color::rgb(0x69, 0x8E, 0x1C),
        track_tick: Color::rgb(0x9E, 0x9F, 0x8F),
        workspace: Color::rgb(0xAA, 0xA7, 0x96),
    },
    metrics: Metrics {
        frame: 4,
        dialog_frame: 3,
        caption_height: 30,
        dialog_caption_height: 29,
        max_caption_height: 26,
        caption_left: 28,
        caption_right: 36,
        caption_button: 21,
        caption_button_gap: 2,
        caption_button_right: 2,
        title_px: 13,
        bottom_corner: 5,
        taskbar_height: 30,
        start_left: 10,
        start_middle: 67,
        start_right: 20,
        task_height: 25,
        task_left: 13,
        task_right: 4,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 0, right: 0, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 3.5 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x86, 0x9F, 0x66),
            inner: Color::rgb(0x86, 0x9F, 0x66),
            down: stops![0.0167: 0x869F66, 0.05: 0xE6F2C5, 0.0833: 0xDDE6B6, 0.1167: 0xBDCC92,
                0.1833: 0xAABA81, 0.25: 0xA3B47E, 0.4833: 0xA5B681, 0.75: 0xBDCC92, 0.85: 0xBDCC92,
                0.9167: 0xB5C78B, 0.95: 0xA2B47E, 0.9833: 0x90A664],
            across: stops![0.0075: 0x708A5C, 0.0224: 0x869F66, 0.0373: 0xA0B37D, 0.1716: 0xAEBF86,
                0.3358: 0xB0C089, 0.8134: 0xA1B37D, 0.9478: 0x96AB79, 0.9627: 0x8DA676,
                0.9776: 0x7B8F65, 0.9925: 0x5A734D],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xC8, 0xCD, 0xB5),
            inner: Color::rgb(0xEF, 0xF2, 0xDA),
            down: stops![0.0167: 0xD3D8BA, 0.05: 0xEFF0D9, 0.1167: 0xDFE0C1, 0.1833: 0xD3D7B9,
                0.4833: 0xD1D6B9, 0.85: 0xDDE0C1, 0.9167: 0xD9DDBE, 0.9833: 0xC8CDB5],
            across: stops![0.0075: 0xC1C9B1, 0.0522: 0xD0D4B7, 0.1716: 0xD6D9BB, 0.8284: 0xCED4B7,
                0.9627: 0xC8D0B5, 0.9925: 0xABB1A0],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0xE8F5CD, 0.0577: 0xD8E5BA, 0.0962: 0xB7C693, 0.1731: 0xA1B282,
                0.25: 0x9CAD7D, 0.4038: 0x9EAE81, 0.7115: 0xB7C693, 0.8269: 0xB7C693,
                0.9038: 0xB0C08D, 0.9808: 0x8A9D71],
            across: stops![0.0075: 0x7E986D, 0.0224: 0x92A97A, 0.2761: 0xAFBF8B, 0.6343: 0xA4B684,
                0.9776: 0x778A64, 0.9925: 0x4D5F42],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0xE7ECD0, 0.0577: 0xDEE5C6, 0.0962: 0xCFD6B1, 0.1731: 0xC1C9A8,
                0.4038: 0xC0C8A6, 0.8269: 0xCED6B1, 0.9038: 0xCAD2B0, 0.9808: 0xB4BD9F],
            across: stops![0.0075: 0xADBC9D, 0.0224: 0xB8C5A4, 0.2463: 0xC9D0AC, 0.5896: 0xC4CDAB,
                0.9776: 0xA8B498, 0.9925: 0x929C87],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x708A5C, 0x869F66, 0xA6BB82, 0x9FB07D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xC5CFB5, 0.625: 0xDEE1C6, 0.875: 0xD3D7BC],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0xC6D695, 0.375: 0xB5C78F, 0.875: 0x5A734D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xDAE1C3, 0.375: 0xD4DABF, 0.625: 0xBBC1AD, 0.875: 0xB4BBA9],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0xC6D695, 0.375: 0xB8C78F, 0.875: 0x5A734D],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0xDBE2C3, 0.375: 0xD5DBC0, 0.625: 0xBCC1AE, 0.875: 0xB3BBA9],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x95A879, 0.119: 0xABB993, 0.1667: 0xADBD95,
                0.3095: 0x99AB7F, 0.5952: 0x97A979, 0.6429: 0x8E9D68, 0.7857: 0x8D9F6A,
                0.8333: 0x889B69, 0.881: 0x81925A, 0.9286: 0x718451, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x97AB7E, 0.1667: 0xABB991, 0.2619: 0xA4B58F,
                0.6429: 0x8D9F68, 0.8333: 0x889B64, 0.9286: 0x718451, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xBAD291, 0.119: 0xCFE4AD, 0.1667: 0xD1E7B0,
                0.3095: 0xBCD495, 0.5952: 0xBAD28F, 0.6429: 0xB0C57F, 0.6905: 0xAFC57C,
                0.7857: 0xB0C781, 0.8333: 0xAAC47E, 0.9286: 0x94AC66, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xBBD495, 0.1667: 0xCEE2AB, 0.2619: 0xC8DFA8,
                0.6429: 0xAFC77E, 0.8333: 0xA9C37A, 0.9286: 0x94AC66, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x505643, 0.1667: 0x62694E, 0.2143: 0x646B4E,
                0.6429: 0x6E7454, 0.9286: 0x676E51, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x505643, 0.1667: 0x626A4E, 0.5952: 0x6A7053,
                0.9286: 0x676E51, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xD9, 0xE7, 0xC9)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xCAD8B6, 0.1667: 0xD7E5C6, 0.2619: 0xCCDCBB,
                0.4524: 0xC8D6B2, 0.5952: 0xCAD8B4, 0.7381: 0xC4D2AB, 0.7857: 0xCAD8B2,
                0.881: 0xBDCCA7, 0.9286: 0xAAB795, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xCAD9B7, 0.1667: 0xD6E3C4, 0.8333: 0xBECFA7,
                0.881: 0xB8C6A1, 0.9286: 0xA3B292, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xD4744C, 0.119: 0xDB8C6A, 0.1667: 0xDB8D6D,
                0.3095: 0xD47650, 0.6429: 0xD57447, 0.7857: 0xD46B39, 0.881: 0xBC5A2B,
                0.9286: 0x9D441F, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xD57750, 0.119: 0xD98461, 0.1667: 0xDA8765,
                0.5952: 0xD56F40, 0.6429: 0xD46C34, 0.7857: 0xD26330, 0.881: 0xC05E32,
                0.9286: 0x9D4925, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xF27B48, 0.119: 0xF08F64, 0.1667: 0xF08F66,
                0.3571: 0xF27F4B, 0.5: 0xF18851, 0.6905: 0xF28B4B, 0.7381: 0xF2894E,
                0.8333: 0xF07B3D, 0.881: 0xE46A2F, 0.9286: 0xCB5922, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xF27D4A, 0.119: 0xF0895C, 0.1667: 0xF08D62,
                0.3571: 0xF18756, 0.5476: 0xF18C57, 0.5952: 0xF28B50, 0.8333: 0xF17A3B,
                0.881: 0xE56F34, 0.9286: 0xC85A28, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x976240, 0.119: 0xAF734D, 0.1667: 0xBC7649,
                0.3095: 0xB35A2E, 0.4048: 0xB35426, 0.6905: 0xBA5828, 0.9286: 0xB65526,
                0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x895433, 0.119: 0xA45E39, 0.1667: 0xB05A31,
                0.2619: 0xB05125, 0.5952: 0xBD5D2C, 0.9286: 0xB65526, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xDE, 0x9C, 0x85)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xBA999A, 0.119: 0xBDA0A7, 0.1667: 0xBDA1A7,
                0.3571: 0xBA9799, 0.7857: 0xBC9E99, 0.881: 0xB69793, 0.9286: 0xAA8C8E,
                0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xBB9A9B, 0.1667: 0xBDA0A7, 0.5952: 0xBC9E98,
                0.8333: 0xB89390, 0.9286: 0xA78589, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x869F66, 0.05: 0xE7F5C7, 0.0833: 0xDDE6B6, 0.1167: 0xBDCC92,
                0.1833: 0xAABA81, 0.25: 0xA3B47E, 0.4833: 0xA5B681, 0.75: 0xBDCC92, 0.85: 0xBDCC92,
                0.9167: 0xB6C88C, 0.9833: 0x90A664],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x32, 0x50, 0x2A),
            inner: Color::rgb(0x89, 0xA7, 0x6D),
            down: stops![0.0167: 0x275821, 0.05: 0x89A76D, 0.1167: 0xCEDCA4, 0.15: 0xE2E9B7,
                0.1833: 0xEAF1BE, 0.2167: 0xE1E6B5, 0.3167: 0xACBC86, 0.7167: 0x557D44,
                0.85: 0x4D8146, 0.95: 0x6CA16C, 0.9833: 0x32502A],
            across: stops![0.0052: 0x86A26D, 0.1082: 0x7B9B65, 0.933: 0x7E9C65, 0.9536: 0x869A6F,
                0.9742: 0x799B66, 0.9948: 0x5E7945],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2C, 0x53, 0x21),
            down: stops![0.0167: 0x1D5E14, 0.05: 0x88B063, 0.1167: 0xD4E69C, 0.15: 0xE8F3AF,
                0.1833: 0xF0FBB7, 0.2167: 0xE8F0AD, 0.2833: 0xBDD389, 0.3167: 0xB0C67C,
                0.4833: 0x87A65F, 0.7167: 0x4F8638, 0.7833: 0x468236, 0.85: 0x448A3B,
                0.9167: 0x549B51, 0.95: 0x63A963, 0.9833: 0x2C5321],
            across: stops![0.0052: 0x85AA64, 0.1082: 0x7AA35B, 0.8093: 0x7FA860, 0.8711: 0x7CA55A,
                0.9227: 0x7FA760, 0.9433: 0x79A061, 0.9536: 0x7F9E62, 0.9742: 0x779A61,
                0.9845: 0x688B56, 0.9948: 0x668046],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x26, 0x44, 0x20),
            down: stops![0.0167: 0x0F290D, 0.05: 0x485B38, 0.1167: 0x9CA97C, 0.15: 0xB2BB8E,
                0.1833: 0xBDC397, 0.3167: 0x879A67, 0.7167: 0x406933, 0.85: 0x386A36,
                0.95: 0x548558, 0.9833: 0x264420],
            across: stops![0.0052: 0x6A8655, 0.1082: 0x5C7B4B, 0.933: 0x5F7C48, 0.9536: 0x657953,
                0.9639: 0x698258, 0.9845: 0x577749, 0.9948: 0x6A7F48],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0xB1B889, 0.06: 0xFEFFE6, 0.1: 0xE5EBCB, 0.14: 0xDDE6C0,
                0.62: 0xC0CCA3, 0.9: 0xC4D299, 0.94: 0xB0B683, 0.98: 0x8FA068],
            across: stops![0.0278: 0x8FA068, 0.0833: 0xE6EEC9, 0.1389: 0xC4D1A5, 0.8611: 0xC4D1A5,
                0.9167: 0xE6EEC9, 0.9722: 0x8FA068],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x748159, 0.06: 0xFAFFE7, 0.1: 0xF0F7D3, 0.14: 0xECF5CC,
                0.66: 0xD1DDB5, 0.9: 0xD2E2AE, 0.94: 0xA6AB83, 0.98: 0x748159],
            across: stops![0.0278: 0x748159, 0.0833: 0xFBFFED, 0.1389: 0xD9E3BA, 0.8611: 0xD9E3BA,
                0.9167: 0xCAD3B0, 0.9722: 0x808770],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0xA0B081, 0.06: 0x636E4F, 0.1: 0x79846D, 0.14: 0x89957B,
                0.94: 0x89957B, 0.98: 0x73825B],
            across: stops![0.0278: 0x424A30, 0.0833: 0x79846D, 0.1389: 0x89957B, 0.9167: 0x89957B,
                0.9722: 0x6B7755],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x96A775, 0.06: 0x76845E, 0.14: 0xA1AF85, 0.9: 0xA3B189,
                0.94: 0x9DAB81, 0.98: 0x6A7951],
            across: stops![0.0278: 0x3E472C, 0.0833: 0x7F8D68, 0.1389: 0xA0AF84, 0.8611: 0xA1B088,
                0.9167: 0x9DAB81, 0.9722: 0x64704D],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0xB1AA65, 0.05: 0xFFFEE8, 0.0833: 0xFCF9D8, 0.1167: 0xF2E8AE,
                0.15: 0xE9E4B0, 0.85: 0xE9E4B0, 0.9167: 0xDCCFA1, 0.95: 0xD5C384, 0.9833: 0xCFBE86],
            across: stops![0.125: 0x938C49, 0.375: 0xF9F3B6, 0.625: 0xF8F3B7, 0.875: 0xE9E4B0],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0xEB, 0xEC, 0xEB), 29)),
            down: stops![0.0652: 0x315F06, 0.1087: 0xFFFFF7, 0.8043: 0xF3EFDA, 0.8913: 0xE2D2B6,
                0.9348: 0x315F06, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x315F06, 0.0333: 0xFAF9E5, 0.94: 0xF8F6E3, 0.9667: 0xEFE9D2,
                0.98: 0x315F06],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0xEB, 0xEC, 0xEB), 29)),
            down: stops![0.0652: 0x315F06, 0.1087: 0xFCC892, 0.1522: 0xECC193, 0.1957: 0xFEFFF1,
                0.8043: 0xF2EDDA, 0.8478: 0xE2964B, 0.8913: 0xCB7824, 0.9348: 0x315F06,
                0.9783: 0xFFFFFF],
            across: stops![0.02: 0x315F06, 0.0333: 0xE9B47C, 0.0467: 0xE8B37C, 0.06: 0xF8F6E4,
                0.94: 0xF7F5E3, 0.9533: 0xE8B47C, 0.9667: 0xE9B47C, 0.98: 0x315F06],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0xEB, 0xEC, 0xEB), 29)),
            down: stops![0.0652: 0x315F06, 0.1087: 0xDECEB2, 0.1957: 0xEDE7D0, 0.7609: 0xE9E3C8,
                0.8913: 0xF8F6E3, 0.9348: 0x315F06, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x315F06, 0.0333: 0xE2D4BE, 0.0733: 0xEBE4CC, 0.9533: 0xECE5CE,
                0.9667: 0xEDE6CE, 0.98: 0x315F06],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC3, 0xB6),
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 6)),
            down: stops![0.0652: 0xC8C3B6, 0.1087: 0xF6F2E8, 0.8913: 0xF6F2E8, 0.9348: 0xC8C3B6],
            across: stops![0.02: 0xC8C3B6, 0.0333: 0xF6F2E8, 0.9667: 0xF6F2E8, 0.98: 0xC8C3B6],
            ..Face::BLANK
        },
        default: Face {
            halo: Some((Color::rgb(0xEB, 0xEC, 0xEB), 29)),
            down: stops![0.0652: 0x315F06, 0.1087: 0xBDD08C, 0.1522: 0xABCA7D, 0.1957: 0xFDFFF2,
                0.8043: 0xF3EFDA, 0.8478: 0x88C050, 0.8913: 0xA4A663, 0.9348: 0x315F06,
                0.9783: 0xFFFFFF],
            across: stops![0.02: 0x315F06, 0.0333: 0x9AC665, 0.0467: 0x9BC664, 0.06: 0xF9F7E4,
                0.94: 0xF8F6E3, 0.9533: 0x9BC765, 0.9667: 0x9BC665, 0.98: 0x315F06],
            ..Face::BLANK
        },
    },
    check_box: CheckBoxFaces {
        normal: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8, 0x1B4A7C],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x1B4A7C, 0xB4B5AB, 0xE5E5D5, 0x1B4A7C],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8,
                0x1B4A7C],
            mark: Some(Color::rgb(0x20, 0x9D, 0x26)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            mark: Some(Color::rgb(0xFB, 0xD4, 0x74)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x1B4A7C, 0xB4B5AB, 0xE5E5D5,
                0x1B4A7C],
            mark: Some(Color::rgb(0x19, 0x82, 0x1D)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC8C7B9],
            mark: Some(Color::rgb(0xC8, 0xC7, 0xB9)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8,
                0x1B4A7C],
            mark: Some(Color::rgb(0x6F, 0xC0, 0x72)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            mark: Some(Color::rgb(0x20, 0x9D, 0x26)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x1D4C7D, 0x6583A4, 0xDFDFDA, 0xF5F7F4, 0x6D8BAD,
                0x1D4E7D],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![0.0385: 0x1D4C7E, 0.1154: 0x6E8581, 0.1923: 0xFCD580, 0.2692: 0xF6D495,
                0.3462: 0xF9CF8D, 0.4231: 0xF1C389, 0.5: 0xF1ECD2, 0.5769: 0xF1BF7E,
                0.6538: 0xF8C770, 0.7308: 0xF3CA73, 0.8077: 0xF9C049, 0.8846: 0x6C7764,
                0.9615: 0x1D4E7D],
            mark: Some(Color::rgb(0xF0, 0xF0, 0xDE)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x1D4C7E, 0x5A7893, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x6886A1, 0x1D4E7D],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x1D4C7D, 0x6583A4, 0xDFDFDA, 0xF5F7F4,
                0x6D8BAD, 0x1D4E7D],
            mark: Some(Color::rgb(0x46, 0xC2, 0x49)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![0.0385: 0x1D4C7E, 0.1154: 0x6E8581, 0.1923: 0xFCD580, 0.2692: 0xF6D495,
                0.3462: 0xF2E299, 0.4231: 0xF1DC99, 0.5: 0xF1ECD2, 0.5769: 0xF1DA94,
                0.7308: 0xF5C76D, 0.8077: 0xF9C049, 0.8846: 0x6C7764, 0.9615: 0x1D4E7D],
            mark: Some(Color::rgb(0x44, 0xC1, 0x45)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x1D4C7E, 0x5A7893, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x6886A1, 0x1D4E7D],
            mark: Some(Color::rgb(0x43, 0xB8, 0x45)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![ramps::RADIO_DISABLED_CHECKED_DOWN; 0xC8C7B9],
            mark: Some(Color::rgb(0xBE, 0xBE, 0xB4)),
            ..Face::BLANK
        },
    },
    group_box: Face { rim: Color::rgb(0xCE, 0xCF, 0xBD), ..Face::BLANK },
    scroll_arrow_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0x8A977A, 0.1471: 0xC8D6B8, 0.3235: 0xC8D6B8,
                0.3824: 0xB2C59F, 0.4412: 0xB2C59F, 0.5: 0xA7B996, 0.6765: 0xA7B996,
                0.7353: 0x9BAE83, 0.8529: 0x8A977A, 0.9118: 0xFAFCFA, 0.9706: 0x93B674],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFAFCFA, 0.1471: 0x8A977A, 0.2059: 0xC8D6B8,
                0.2647: 0xB2C29E, 0.7353: 0xB2C29E, 0.7941: 0xC8D6B8, 0.8529: 0x8A977A,
                0.9118: 0xFAFCFA, 0.9706: 0xB3BFA3],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xFAFCFA, 0.0882: 0x98A974, 0.1471: 0xD6E7B7, 0.5588: 0xD6E7B7,
                0.6176: 0xCDDFAB, 0.7353: 0xCDDFAB, 0.7941: 0xC1D298, 0.8529: 0x98A974,
                0.9118: 0xFAFCFA, 0.9706: 0x7DAB59],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFAFCFA, 0.1471: 0x98A974, 0.2059: 0xD6E7B7,
                0.2647: 0xC5D4A7, 0.7353: 0xC5D4A7, 0.7941: 0xD6E7B7, 0.8529: 0x98A974,
                0.9118: 0xFAFCFA, 0.9706: 0xAFBE9B],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0x7C8D68, 0.1471: 0x829270, 0.6765: 0x83956D,
                0.7941: 0x7D9166, 0.8529: 0x72805F, 0.9118: 0xFAFCFA, 0.9706: 0x93B674],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFAFCFA, 0.1471: 0x72805F, 0.2059: 0x849470,
                0.2647: 0x8CA075, 0.4412: 0x93A87D, 0.7353: 0x8CA075, 0.7941: 0x849470,
                0.8529: 0x72805F, 0.9118: 0xFAFCFA, 0.9706: 0xD0CFCD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xED, 0xEE, 0xE4),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xF0EFEA, 0.1471: 0xF6F7F4, 0.8529: 0xE4E4DA,
                0.9118: 0xFFFFFF, 0.9706: 0xCACAB8],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xEDEDE7, 0.2059: 0xF4F5F0,
                0.7353: 0xEBECE5, 0.8529: 0xE5E5DC, 0.9118: 0xFFFFFF, 0.9706: 0xD6D7C7],
            ..Face::BLANK
        },
    },
    scroll_arrow_left: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x8A977A, 0.2059: 0xC8D6B8,
                0.3235: 0x9EB18A, 0.6176: 0x9CAE83, 0.7353: 0x90A572, 0.7941: 0x90A572,
                0.8529: 0x8A977A, 0.9118: 0xFAFCFA, 0.9706: 0x87B266],
            across: stops![0.0294: 0xFAFCFA, 0.0882: 0x8A977A, 0.1471: 0xC8D6B8, 0.7941: 0xC8D6B8,
                0.8529: 0x8A977A, 0.9118: 0xFAFCFA, 0.9706: 0xC2C6B9],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFAFCFA, 0.1471: 0x98A974, 0.2059: 0xD6E7B7,
                0.2647: 0xC5D4A7, 0.3824: 0xC7D8A6, 0.5588: 0xC1D298, 0.7941: 0xBECF93,
                0.8529: 0x98A974, 0.9118: 0xFFFFFF, 0.9706: 0x87B266],
            across: stops![0.0294: 0xFAFCFA, 0.0882: 0x98A974, 0.1471: 0xD6E7B7, 0.7941: 0xD6E7B7,
                0.8529: 0x98A974, 0.9118: 0xFAFCFA, 0.9706: 0xC1C8B5],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFAFCFA, 0.1471: 0x72805F, 0.2059: 0x869B71,
                0.3824: 0x8DA275, 0.7353: 0x89A06B, 0.7941: 0x72805F, 0.8529: 0xFFFFFF,
                0.9118: 0xFAFCFA, 0.9706: 0x87B266],
            across: stops![0.0294: 0xF5F2F4, 0.0882: 0x72805F, 0.1471: 0x829270, 0.2647: 0x8BA074,
                0.5588: 0x8DA277, 0.6765: 0x8BA074, 0.7941: 0x829270, 0.8529: 0x72805F,
                0.9118: 0xFAFCFA, 0.9706: 0xDFD7E0],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xED, 0xEE, 0xE4),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xEDEDE7, 0.2059: 0xF4F5F0,
                0.7353: 0xEBECE5, 0.8529: 0xE5E5DC, 0.9118: 0xFFFFFF, 0.9706: 0xD6D7C7],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xF0EFEA, 0.1471: 0xF6F7F4, 0.8529: 0xE4E4DA,
                0.9118: 0xFFFFFF, 0.9706: 0xCACAB8],
            ..Face::BLANK
        },
    },
    scroll_thumb_v: LitGreyedFaces {
        normal: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0x96A880, 0.1136: 0xADBB9B, 0.1591: 0xA1B58B,
                0.8409: 0xA1B58B, 0.8864: 0x879B70, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x8A9F70, 0.2059: 0x9EB18A,
                0.2647: 0xA2B391, 0.6176: 0x9BAE83, 0.7353: 0x90A572, 0.8529: 0x889B70,
                0.9118: 0xFFFFFF, 0.9706: 0x879174],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECEA0, 0.1136: 0xCFDAB3, 0.1591: 0xC7D8A6,
                0.8409: 0xC7D8A6, 0.8864: 0xB6C594, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            across: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xB8CA93, 0.2059: 0xC4D4A7,
                0.4412: 0xC7D8A6, 0.7941: 0xBECF93, 0.8529: 0xB8C594, 0.9118: 0xFFFFFF,
                0.9706: 0x879174],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECEA0, 0.1136: 0xCFDAB3, 0.1591: 0xC7D8A6,
                0.8409: 0xC7D8A6, 0.8864: 0xB6C594, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            across: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xB8CA93, 0.2059: 0xC4D4A7,
                0.4412: 0xC7D8A6, 0.7941: 0xBECF93, 0.8529: 0xB8C594, 0.9118: 0xFFFFFF,
                0.9706: 0x879174],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0x96A880, 0.1136: 0xADBB9B, 0.1591: 0xA1B58B,
                0.8409: 0xA1B58B, 0.8864: 0x879B70, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x8A9F70, 0.2059: 0x9EB18A,
                0.2647: 0xA2B391, 0.6176: 0x9BAE83, 0.7353: 0x90A572, 0.8529: 0x889B70,
                0.9118: 0xFFFFFF, 0.9706: 0x879174],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x8A9F70, 0.2059: 0x9EB18A,
                0.3824: 0xA1B58B, 0.6176: 0x9BAE83, 0.7353: 0x90A572, 0.7941: 0x90A572,
                0.8529: 0x889B70, 0.9118: 0xFFFFFF, 0.9706: 0x879174],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0x96A880, 0.1136: 0xADBB9B, 0.1591: 0xA1B58B,
                0.8409: 0xA1B58B, 0.8864: 0x879B70, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xB8CA93, 0.2059: 0xC4D4A7,
                0.4412: 0xC7D8A6, 0.7941: 0xBECF93, 0.8529: 0xB8C594, 0.9118: 0xFFFFFF,
                0.9706: 0x879174],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECEA0, 0.1136: 0xCFDAB3, 0.1591: 0xC7D8A6,
                0.8409: 0xC7D8A6, 0.8864: 0xB6C594, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xB8CA93, 0.2059: 0xC4D4A7,
                0.4412: 0xC7D8A6, 0.7941: 0xBECF93, 0.8529: 0xB8C594, 0.9118: 0xFFFFFF,
                0.9706: 0x879174],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECEA0, 0.1136: 0xCFDAB3, 0.1591: 0xC7D8A6,
                0.8409: 0xC7D8A6, 0.8864: 0xB6C594, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x8A9F70, 0.2059: 0x9EB18A,
                0.3824: 0xA1B58B, 0.6176: 0x9BAE83, 0.7353: 0x90A572, 0.7941: 0x90A572,
                0.8529: 0x889B70, 0.9118: 0xFFFFFF, 0.9706: 0x879174],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0x96A880, 0.1136: 0xADBB9B, 0.1591: 0xA1B58B,
                0.8409: 0xA1B58B, 0.8864: 0x879B70, 0.9318: 0xFFFFFF, 0.9773: 0x7D8D5F],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face {
            rim: Color::rgb(0xCC, 0xDE, 0xA9),
            down: stops![0.0625: 0xCCDEA9, 0.1875: 0x879B70],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xE9, 0xF5, 0xD2),
            down: stops![0.0625: 0xE9F5D2, 0.1875: 0xB1C48C],
            ..Face::BLANK
        },
        disabled: Some(Face {
            rim: Color::rgb(0xCC, 0xDE, 0xA9),
            down: stops![0.0625: 0xCCDEA9, 0.1875: 0x879B70],
            ..Face::BLANK
        }),
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xD6D5C0, 0.0882: 0xE2DED1, 0.7941: 0xFDFDF7, 0.9118: 0xFDFDF7,
                0.9706: 0xD6D5C0],
            ..Face::BLANK
        },
        disabled: Face {
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xFE, 0xFE, 0xFC),
            inner: Color::rgb(0xFE, 0xFE, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xFCFBF9],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xFD, 0xFD, 0xF7),
            inner: Color::rgb(0xFD, 0xFD, 0xF7),
            halo: None,
            down: stops![0.0294: 0xD6D5C0, 0.0882: 0xE2DED1, 0.7941: 0xFDFDF7, 0.9118: 0xFDFDF7,
                0.9706: 0xD6D5C0],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xF5F7F0],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xFE, 0xFE, 0xFC),
            inner: Color::rgb(0xFE, 0xFE, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xFCFBF9],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0x9F, 0xB7, 0x7C), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            inner: Color::rgb(0xF5, 0xF4, 0xE9),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0x8A977A, 0.0882: 0xC8D6B8, 0.2059: 0x9EB18A, 0.6765: 0x9CAE83,
                0.7941: 0x96AB79, 0.9118: 0x90A572, 0.9706: 0x8A977A],
            across: stops![0.0333: 0x8A977A, 0.1: 0xC8D6B8, 0.1667: 0x9EB18A, 0.8333: 0x9EB18A,
                0.9: 0xC8D6B8, 0.9667: 0x8A977A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x98A974, 0.0882: 0xD6E7B7, 0.1471: 0xC5D4A7, 0.3235: 0xC7D8A6,
                0.5: 0xC3D3A1, 0.5588: 0xC1D298, 0.9118: 0xBECF93, 0.9706: 0x98A974],
            across: stops![0.0333: 0x98A974, 0.1: 0xD6E7B7, 0.1667: 0xC4D4A7, 0.8333: 0xC4D4A7,
                0.9: 0xD6E7B7, 0.9667: 0x98A974],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x72805F, 0.0882: 0x869B71, 0.3235: 0x8DA275, 0.9118: 0x89A06B,
                0.9706: 0x72805F],
            across: stops![0.0333: 0x72805F, 0.1667: 0x8CA177, 0.3: 0x96AB7F, 0.7667: 0x93A87C,
                0.8333: 0x8CA177, 0.9667: 0x72805F],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE5, 0xE5, 0xDC),
            inner: Color::rgb(0xEA, 0xEB, 0xE3),
            down: stops![0.0294: 0xEDEDE7, 0.1471: 0xF4F5F0, 0.8529: 0xEBECE5, 0.9706: 0xE5E5DC],
            across: stops![0.0333: 0xEBECE4, 0.1: 0xF2F4ED, 0.9667: 0xE6E7DD],
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0x98, 0xAA, 0x9A),
            down: stops![0.0833: 0xFFFFF7, 0.1944: 0xFEFFF1, 0.3611: 0xFAFAE8, 0.9167: 0xF5F3DF,
                0.9722: 0xF2EDDA],
            across: stops![0.0: 0xFFFFFF, 0.625: 0xFFFFFF, 0.7083: 0xFBF7F5, 0.7917: 0xF6EFEC],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x98, 0xAA, 0x9A),
            down: stops![0.0833: 0xE2964B, 0.1666: 0xE29B54, 0.1667: 0xFEFFF1, 0.3611: 0xFAFAE8,
                0.9167: 0xF5F3DF, 0.9722: 0xF2EDDA],
            across: stops![0.0: 0xFFFFFF, 0.625: 0xFFFFFF, 0.7083: 0xFBF7F5, 0.7917: 0xF6EFEC],
            mark: Some(Color::rgb(0xCB, 0x78, 0x24)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x8E, 0x98, 0x9A),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xE2964B, 0xE29B54, 0xFCFEFE, 0xFCFEFE],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xCB, 0x78, 0x24)),
            ..Face::BLANK
        },
    },
    tab_pane: RestFaces {
        normal: Face {
            rim: Color::rgb(0x8E, 0x98, 0x9A),
            inner: Color::rgb(0xFC, 0xFE, 0xFE),
            down: stops![0.0: 0xFCFEFE, 0.6: 0xF5F3ED],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xCFCDBD, 0xE2E0CE],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x666667, 0xBCBCBD, 0xEEEDEE, 0xFFFFFF,
            0xFFFFFF, 0xEEEDEE, 0x666667],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0xEAB790, 0.3571: 0xE38741, 0.6429: 0xE7A26E, 0.7857: 0xEABA97,
            0.9286: 0xEBC8AB],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9B9A97, 0xF3F1E8, 0xEFEFDF, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0x8EC962, 0.119: 0x79BE45, 0.1667: 0x5EAE20],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF1F3EC, 0.8636: 0xC1C1BD,
                0.9545: 0x748490],
            mark: Some(Color::rgb(0x4B, 0x8A, 0x19)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0xF8B670, 0.1667: 0xF49630],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF7F5F4, 0.6818: 0xF3F0ED, 0.8636: 0xC1C0BE,
                0.9545: 0x748490],
            mark: Some(Color::rgb(0xBC, 0x76, 0x29)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0x8BB455, 0.1667: 0x558F0D],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF1F3EC, 0.8636: 0xC1C1BD,
                0.9545: 0x748490],
            mark: Some(Color::rgb(0x45, 0x71, 0x0B)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xBD, 0xB9, 0xA9),
            down: stops![0.0238: 0xD5CFC4, 0.119: 0xCECBBC, 0.1667: 0xF5F6E8],
            across: stops![ramps::TRACKBAR_THUMB_DISABLED_ACROSS; 0xD6D3C2, 0xF8F8EC, 0xF5F6E8,
                0xE3E3D7, 0xBDB9A9],
            ..Face::BLANK
        },
    },
    trackbar_track_v: Face {
        across: stops![ramps::TRACKBAR_TRACK_V_NORMAL_ACROSS; 0x969591, 0xEAEBE3, 0xF3F2E9,
            0xFFFEFE],
        ..Face::BLANK
    },
    trackbar_thumb_v: LitFaces {
        normal: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF2F4ED, 0.8636: 0xC1C1BD,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB3C1CB, 0x92CE64, 0x7CC644,
                0xF2F4ED, 0xF2F4ED, 0x58A51E, 0x50901B, 0x748490],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF2F4ED, 0.8636: 0xC1C1BD,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB3C1CB, 0xFEC569, 0xFEBC4B,
                0xF2F4ED, 0xF2F4ED, 0xE6A022, 0xC88C22, 0x748490],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF8F6F3, 0.6818: 0xF4F2ED, 0.8636: 0xC1C0BD,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB3C1CB, 0x9EAB5F, 0x8A9841,
                0xF5F2EE, 0xF2F4ED, 0x50820C, 0x46750D, 0x748490],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0x8A977A, 0.1875: 0xC8D6B8, 0.4375: 0x9CAE83, 0.6875: 0x91A66E,
                0.8125: 0x90A572, 0.9375: 0x8A977A],
            across: stops![0.0333: 0x8A977A, 0.1: 0xC8D6B8, 0.9: 0xC8D6B8, 0.9667: 0x8A977A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x98A974, 0.1875: 0xD6E7B7, 0.3125: 0xC5D4A7, 0.8125: 0xBECF93,
                0.9375: 0x98A974],
            across: stops![0.0333: 0x98A974, 0.1: 0xD6E7B7, 0.9: 0xD6E7B7, 0.9667: 0x98A974],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x72805F, 0.1875: 0x8BA074, 0.4375: 0x91A877, 0.5625: 0x8EA56D,
                0.8125: 0x8EA66E, 0.9375: 0x72805F],
            across: stops![0.0333: 0x72805F, 0.1: 0x829270, 0.2333: 0x8BA074, 0.5667: 0x8DA277,
                0.7667: 0x8DA177, 0.9: 0x829270, 0.9667: 0x72805F],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE6, 0xE7, 0xDD),
            inner: Color::rgb(0xEA, 0xEB, 0xE2),
            down: stops![0.0625: 0xEBECE4, 0.1875: 0xF2F5EE, 0.9375: 0xEFEFEB],
            across: stops![0.0333: 0xF0EFEA, 0.1: 0xF6F7F4, 0.7667: 0xEEEFE8, 0.9667: 0xE5E5DC],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0x8A977A, 0.1875: 0xC8D6B8, 0.4375: 0x9EB18A, 0.5625: 0xA1B58B,
                0.6875: 0x91A66E, 0.8125: 0x90A572, 0.9375: 0x8A977A],
            across: stops![0.0333: 0x8A977A, 0.1: 0xC8D6B8, 0.9: 0xC8D6B8, 0.9667: 0x8A977A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x98A974, 0.1875: 0xD6E7B7, 0.3125: 0xC5D4A7, 0.5625: 0xC7D8A6,
                0.8125: 0xBECF93, 0.9375: 0x98A974],
            across: stops![0.0333: 0x98A974, 0.1: 0xD6E7B7, 0.9: 0xD6E7B7, 0.9667: 0x98A974],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x72805F, 0.1875: 0x8BA074, 0.4375: 0x93A87C, 0.5625: 0x93A87A,
                0.6875: 0x8EA56D, 0.8125: 0x8EA66E, 0.9375: 0x72805F],
            across: stops![0.0333: 0x72805F, 0.1: 0x829270, 0.2333: 0x8BA074, 0.5: 0x8DA277,
                0.7667: 0x8BA074, 0.9: 0x829270, 0.9667: 0x72805F],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE5, 0xE5, 0xDC),
            inner: Color::rgb(0xEA, 0xEB, 0xE2),
            down: stops![0.0625: 0xF0EFEA, 0.5625: 0xEEEFE8, 0.9375: 0xE5E5DC],
            across: stops![0.0333: 0xE6E7DD, 0.1: 0xEFEFEB, 0.5: 0xEAEBE2, 0.7: 0xEFEFEB,
                0.9667: 0xE5E5DC],
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x95A879, 0.119: 0xABB993, 0.2143: 0xB0BF9D,
                0.2619: 0xB0BD9A, 0.3095: 0x9EAE82, 0.3571: 0x97AB7E, 0.5: 0x9FAF85,
                0.7381: 0x929F6E, 0.8333: 0x889B69, 0.881: 0x81925A, 0.9286: 0x718451,
                0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x97AB7E, 0.1667: 0xABB991, 0.2143: 0xA4B58F,
                0.6429: 0x909F68, 0.8333: 0x889B64, 0.9286: 0x718451, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xBAD291, 0.119: 0xCFE4AD, 0.2619: 0xD8EABD,
                0.3095: 0xD0E4AD, 0.3571: 0xBBD495, 0.4524: 0xC2D99D, 0.5476: 0xBFD499,
                0.8333: 0xAAC47E, 0.9286: 0x94AC66, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xBBD495, 0.1667: 0xCEE2AB, 0.5476: 0xB8CF8B,
                0.5952: 0xBCD295, 0.6429: 0xB3C77F, 0.8333: 0xA9C37A, 0.9286: 0x94AC66,
                0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x505643, 0.1667: 0x62694E, 0.6429: 0x6B7153,
                0.9286: 0x676E51, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x505643, 0.1667: 0x626A4E, 0.4524: 0x646B50,
                0.6429: 0x6E7454, 0.9286: 0x676E51, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0x74, 0x98, 0xD3)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xCAD8B6, 0.2143: 0xE2ECD3, 0.2619: 0xE2EDD2,
                0.3095: 0xD6E3C4, 0.4048: 0xCBDAB9, 0.5476: 0xCFDEBD, 0.8333: 0xC6D5AF,
                0.881: 0xBDCCA7, 0.9286: 0xAAB795, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xCAD9B7, 0.1667: 0xD6E3C4, 0.4048: 0xCFDCB9,
                0.4524: 0xD1DFBF, 0.5: 0xCCD9B5, 0.5952: 0xCFDEBD, 0.6429: 0xC6D5AE,
                0.8333: 0xBECFA7, 0.881: 0xB8C6A1, 0.9286: 0xA3B292, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    size_box: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xB6, 0xB4, 0x9E),
            down: stops![ramps::SIZE_BOX_NORMAL_DOWN; 0xB6B39F, 0xB6B4A0, 0xFFFFFF, 0xB6B39F,
                0xB6B4A0, 0xFFFFFF, 0xB6B39F, 0xB6B4A0, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    toolbar_button: ToolbarFaces {
        hot: Face {
            rim: Color::rgb(0xCC, 0xCC, 0xC1),
            down: stops![0.0132: 0xCCCCC1, 0.0395: 0xFEFFFD, 0.2237: 0xF5F7F0, 0.8816: 0xF0F2E9,
                0.9079: 0xEDEEE4, 0.9605: 0xD6D1C5, 0.9868: 0xCCCCC1],
            across: stops![0.0556: 0xCCCCC1, 0.1667: 0xF4F5EE, 0.6111: 0xF2F3EC, 0.8333: 0xE8E6DD,
                0.9444: 0xCCCCC1],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x9A, 0x9B, 0x8F),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x9A9B8F, 0xDBD9CF, 0xE7E5DF, 0xDFDED7,
                0xEAEAE5, 0x9A9B8F],
            across: stops![0.0556: 0x9A9B8F, 0.1667: 0xDDDBD4, 0.8333: 0xE4E2DB, 0.9444: 0x9A9B8F],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x77, 0x93, 0xAD),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x7793AD, 0xFFFFFF, 0xFFFFFF,
                0x7793AD],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x7793AD, 0xFFFFFF, 0xFFFFFF,
                0x7793AD],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x77, 0x93, 0xAD),
            down: stops![0.0132: 0x7793AD, 0.0395: 0xFFFFFF, 0.9079: 0xFCFAF9, 0.9605: 0xE3DDD7,
                0.9868: 0x7793AD],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x7793AD, 0xFFFEFE, 0xFEFDFD,
                0xF2F0EC, 0x7793AD],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xC8, 0xC6, 0xAD), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xCB, 0xC9, 0xB9),
            inner: Color::rgb(0xDE, 0xDD, 0xC6),
            down: stops![0.0385: 0xF0F1E7, 0.7308: 0xE9E9D8, 0.8846: 0xDEDDC8, 0.9615: 0xCBC9B9],
            across: stops![0.0016: 0xF0F3F1, 0.9922: 0xEDEBD5, 0.9984: 0xECE9CC],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xD7D2BB, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    header_item: LitFaces {
        normal: Face {
            down: stops![0.025: 0xEAEBDA, 0.825: 0xEAEBDA, 0.975: 0xC9C6B6],
            across: stops![0.0278: 0xEAEBDA, 0.8611: 0xEAEBDA, 0.9167: 0xC5C4B0, 0.9722: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFAF9F5, 0.825: 0xFAF9F5, 0.875: 0xE29B54, 0.925: 0xE2964B,
                0.975: 0xCB7824],
            across: stops![0.0278: 0xFAF8F4, 0.9722: 0xFAF9F5],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xA2, 0xA3, 0x94),
            down: stops![0.025: 0xBFC0B6, 0.125: 0xDDDEDA, 0.925: 0xDDDEDA, 0.975: 0xA2A394],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xEDECD7, 0.825: 0xEDECD7, 0.975: 0xC9C6B6],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0x9C9B8C, 0.0652: 0xC3C2B6, 0.1522: 0xE9E8D8, 0.1957: 0xEFEEDD,
                0.8043: 0xEEEBDE, 0.9348: 0xE8E7D8, 0.9783: 0xDCDDDB],
            across: stops![0.0074: 0xF1F3EB, 0.9926: 0xEDECD7],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces {
        normal: Face { across: stops![0.5: 0xC5C4B0, 0.8333: 0xFFFFFF], ..Face::BLANK },
    },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0xC7, 0xD7, 0xA9),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0xC8D8AA, 0xA0BB81],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFE, 0xFC, 0xE9),
            down: stops![0.1667: 0xF0F3D5],
            across: stops![0.0027: 0xFFFDEB, 0.9973: 0xDDE6B6],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xFFFFFF, 0xF5F6EB, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0xC6, 0xD0, 0xB8),
        inner: Color::rgb(0xEC, 0xF0, 0xE5),
        halo: Some((Color::rgb(0x6B, 0x7A, 0x3A), 64)),
        mark: Some(Color::rgb(0x47, 0x6A, 0x1F)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0xC6, 0xD0, 0xB8),
        inner: Color::rgb(0xEC, 0xF0, 0xE5),
        halo: Some((Color::rgb(0x6B, 0x7A, 0x3A), 64)),
        mark: Some(Color::rgb(0x69, 0x8E, 0x1C)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xAA, 0xA7, 0x96),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xF3F3F8, 0xEDEBD4],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xCC, 0xCC, 0xC1),
        down: stops![0.0294: 0xCCCCC1, 0.0882: 0xFEFFFD, 0.3235: 0xF5F7F0, 0.7353: 0xF0F2E9,
            0.7941: 0xEDEEE4, 0.9118: 0xD6D1C5, 0.9706: 0xCCCCC1],
        across: stops![0.025: 0xCCCCC1, 0.075: 0xF3F4EC, 0.125: 0xF3F5ED, 0.825: 0xF1F3EB,
            0.925: 0xE7E5DB, 0.975: 0xCCCCC1],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x9A, 0x9B, 0x8F),
        down: stops![0.0294: 0x9A9B8F, 0.0882: 0xDBD9CF, 0.2059: 0xE7E5DF, 0.7353: 0xDFDED7,
            0.9118: 0xEAEAE5, 0.9706: 0x9A9B8F],
        across: stops![0.025: 0x9A9B8F, 0.075: 0xDDDCD2, 0.225: 0xE1DFD9, 0.925: 0xE4E2DB,
            0.975: 0x9A9B8F],
        ..Face::BLANK
    },
    places_bar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE5, 0xE4, 0xD1),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![ramps::PLACES_BAR_NORMAL_DOWN; 0xE5E4D1, 0xFFFFFF, 0xF9F9F3, 0xF9F9F3,
                0xFFFFFF, 0xC8C6B7],
            ..Face::BLANK
        },
    },
    tray_arrow: ArrowRecipe {
        radius: 9.5,
        rim_width: 1.0,
        rim: [Color::rgb(0x85, 0x84, 0x6C), Color::rgb(0xF2, 0xF2, 0xEA)],
        rim_axis: DIAGONAL,
        shading: Shading::Lit,
        chevron: BOLD,
        states: [
            lit(
                [
                    Color::rgb(0xF0, 0xC8, 0x96),
                    Color::rgb(0xC8, 0x9A, 0x72),
                    Color::rgb(0xA8, 0x78, 0x58),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xFF, 0xFF, 0xFF),
            ),
            lit(
                [
                    Color::rgb(0xF6, 0xE6, 0xA8),
                    Color::rgb(0xD4, 0xC0, 0x82),
                    Color::rgb(0xB0, 0xA4, 0x6C),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xFF, 0xFF, 0xFF),
            ),
            lit(
                [
                    Color::rgb(0xBA, 0xA4, 0x82),
                    Color::rgb(0x94, 0x82, 0x66),
                    Color::rgb(0x7A, 0x6A, 0x50),
                ],
                Color::rgb(0xCA, 0xC2, 0xB4),
                Color::rgb(0xCA, 0xC2, 0xB4),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0xC9D9A4, 0.08: 0xAEC284, 0.5: 0x99AE70, 0.92: 0x8BA063, 1.0: 0x6F8450],
        edge: Color::rgb(0x8F, 0xA3, 0x6A),
        accent: Color::rgb(0xE4, 0xB8, 0x5C),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x4F, 0x5F, 0x33),
        places: Color::rgb(0xEE, 0xF2, 0xDF),
        places_edge: Color::rgb(0xC2, 0xCF, 0xA0),
        places_ink: Color::rgb(0x3A, 0x47, 0x21),
        rule: Color::rgb(0xD6, 0xD8, 0xC4),
    },
    welcome_band: Color::rgb(0x3F, 0x4D, 0x24),
    welcome_field: Color::rgb(0x5C, 0x6A, 0x43),
    welcome_glow: Color::rgb(0x68, 0x7C, 0x3A),
    welcome_rule: Color::rgb(0xE8, 0xF0, 0xD0),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x68, 0x7C, 0x44),
    welcome_tile_frame: Color::rgb(0xFA, 0xFC, 0xF2),
};

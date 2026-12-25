use super::*;
use crate::theme::Color;

pub const CARBON: Scheme = Scheme {
    name: "carbon",
    system: System {
        active_title: Color::rgb(0xA4, 0x63, 0x13),
        gradient_active_title: Color::rgb(0xA4, 0x63, 0x13),
        inactive_title: Color::rgb(0x6F, 0xA1, 0xD9),
        gradient_inactive_title: Color::rgb(0x83, 0xB7, 0xE3),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        button_face: Color::rgb(0xEB, 0xE9, 0xED),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xDC, 0xDF, 0xE4),
        button_shadow: Color::rgb(0xA7, 0xA6, 0xAA),
        button_dk_shadow: Color::rgb(0x85, 0x87, 0x8C),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x18, 0x16, 0x13),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0xA4, 0x63, 0x13),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xA7, 0xA6, 0xAA),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFF, 0xFF, 0xE1),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0xA4, 0x63, 0x13),
        menu_bar: Color::rgb(0xEB, 0xE9, 0xED),
        hot_light: Color::rgb(0x3B, 0x1F, 0x00),
        menu_band: Color::rgb(0x24, 0x20, 0x1B),
        gradient_menu_band: Color::rgb(0xA4, 0x63, 0x13),
        menu_band_top: Color::rgb(0x00, 0x00, 0x00),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xFF, 0xFF, 0xFF),
        title_shadow: Color::rgb(0x00, 0x00, 0x00),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x00, 0x00, 0x00),
        bar_text: Color::rgb(0xFF, 0xFF, 0xFF),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0xA7, 0xA6, 0xAA),
        group_label: Color::rgb(0xA4, 0x63, 0x13),
        calendar_letters: Color::rgb(0x3B, 0x1F, 0x00),
        toolbar_pressed: Color::rgb(0x00, 0x00, 0x00),
        toolbar_disabled: Color::rgb(0xA7, 0xA6, 0xAA),
        toolbar_drop_disabled: Color::rgb(0xC9, 0xC9, 0xC2),
        rebar_label: Color::rgb(0x00, 0x00, 0x00),
        task_title: Color::rgb(0xD2, 0xD6, 0xD9),
        task_title_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_link: Color::rgb(0x1E, 0x2D, 0x3B),
        task_link_hot: Color::rgb(0xA4, 0x63, 0x13),
        track_tick: Color::rgb(0xA1, 0xA1, 0x92),
        workspace: Color::rgb(0xA7, 0xA6, 0xAA),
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
        start_right: 22,
        task_height: 25,
        task_left: 13,
        task_right: 12,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 2, right: 1, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 1.5 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x0C, 0x0B, 0x09),
            inner: Color::rgb(0x17, 0x15, 0x14),
            down: stops![0.0167: 0x141311, 0.05: 0x93744E, 0.0833: 0x655440, 0.3833: 0x484644,
                0.4833: 0x3E3C3A, 0.5167: 0x292725, 0.95: 0x171514, 0.9833: 0x0C0B09],
            across: stops![0.0075: 0x0C0B09, 0.0224: 0x745E44, 0.0373: 0x302E2C, 0.0522: 0x292725,
                0.9478: 0x292725, 0.9627: 0x312F2D, 0.9776: 0x745E44, 0.9925: 0x0C0B09],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x00, 0x00),
            inner: Color::rgb(0x25, 0x23, 0x22),
            down: stops![0.0167: 0x010000, 0.05: 0x252322, 0.0833: 0x090807, 0.4833: 0x060504,
                0.5167: 0x030202, 0.95: 0x030202, 0.9833: 0x181715],
            across: stops![0.0075: 0x010000, 0.0224: 0x252322, 0.0373: 0x030202, 0.0821: 0x040303,
                0.9179: 0x040303, 0.9627: 0x030202, 0.9776: 0x252322, 0.9925: 0x010000],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x131110, 0.0577: 0x816849, 0.0962: 0x63533F, 0.3269: 0x4B4947,
                0.3654: 0x3F3D3B, 0.4038: 0x3C3B39, 0.4423: 0x272624, 0.9423: 0x161413,
                0.9808: 0x0B0A08],
            across: stops![0.0075: 0x242220],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x010000, 0.0577: 0x252321, 0.0962: 0x090806, 0.3269: 0x080706,
                0.4038: 0x060504, 0.4423: 0x020201, 0.9423: 0x020201, 0.9808: 0x171614],
            across: stops![0.0075: 0x020201],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x0C0B09, 0x7A6346, 0x343230, 0x1D1B19],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x010000, 0.375: 0x252322, 0.625: 0x030202, 0.875: 0x181715],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x1D1B19, 0.375: 0x343230, 0.625: 0x7A6346, 0.875: 0x0C0B09],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x181715, 0.375: 0x030202, 0.625: 0x252322, 0.875: 0x010000],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x1D1B19, 0.375: 0x343230, 0.625: 0x7A6346, 0.875: 0x0C0B09],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x181715, 0.375: 0x030202, 0.625: 0x252322, 0.875: 0x010000],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x2C, 0x2A, 0x29),
            down: stops![0.0238: 0x2C2A29, 0.0714: 0x5F5D5B, 0.119: 0x514F4D, 0.4048: 0x42413F,
                0.4524: 0x353331, 0.5476: 0x292826, 0.6429: 0x292725, 0.8333: 0x373634,
                0.9286: 0x666462, 0.9762: 0x110F0E],
            across: stops![0.0238: 0x1E1C1B, 0.0714: 0x4A4947, 0.119: 0x373634, 0.2143: 0x373634,
                0.2619: 0x43413F, 0.5476: 0x43413F, 0.5952: 0x373634, 0.881: 0x373634,
                0.9286: 0x4A4947, 0.9762: 0x1E1C1B],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2C, 0x2A, 0x29),
            down: stops![0.0238: 0x2D2B29, 0.0714: 0x605E5C, 0.119: 0x555351, 0.4048: 0x5A5856,
                0.4524: 0x504F4D, 0.5952: 0x4F4E4C, 0.6429: 0x474543, 0.8333: 0x62615F,
                0.9286: 0x898785, 0.9762: 0x302E2C],
            across: stops![0.0238: 0x211F1D, 0.0714: 0x52504E, 0.119: 0x464442, 0.5: 0x6E6C6A,
                0.5952: 0x696765, 0.881: 0x464442, 0.9286: 0x52514F, 0.9762: 0x211F1D],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x03, 0x02, 0x02),
            down: stops![0.0238: 0x000000, 0.119: 0x262422, 0.2619: 0x151312, 0.4048: 0x0B0A08,
                0.4524: 0x030302, 0.8333: 0x030202, 0.881: 0x050403, 0.9286: 0x2A2927,
                0.9762: 0x090807],
            across: stops![0.0238: 0x030202, 0.0714: 0x0E0D0B, 0.1667: 0x050403, 0.2619: 0x0A0907,
                0.8333: 0x050403, 0.9286: 0x0E0D0B, 0.9762: 0x010100],
            mark: Some(Color::rgb(0xAC, 0xAA, 0xA7)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x00, 0x00),
            down: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            across: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x2B, 0x29, 0x27),
            down: stops![0.0238: 0x2B2927, 0.0714: 0xEE8D78, 0.119: 0xDA7058, 0.2143: 0xE7644B,
                0.2619: 0xD16951, 0.3095: 0xE45D4A, 0.4048: 0xE8543F, 0.4524: 0xDA2D13,
                0.5: 0xD32B10, 0.5952: 0xED2B0D, 0.6429: 0xF23015, 0.6905: 0xF73C23,
                0.7381: 0xE95132, 0.7857: 0x878583, 0.8333: 0x908E8C, 0.881: 0xF6886D,
                0.9286: 0xF2AE9D, 0.9762: 0x100E0D],
            across: stops![0.0238: 0x1D1C1A, 0.0714: 0xEB7964, 0.119: 0xF0563A, 0.1667: 0xF55237,
                0.2619: 0xD75E48, 0.3095: 0xD56652, 0.5: 0xDD634B, 0.5952: 0xE36551,
                0.7381: 0xDC5E44, 0.8333: 0xF65237, 0.881: 0xF1563A, 0.9286: 0xF07B60,
                0.9762: 0x1D1C1A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2B, 0x29, 0x27),
            down: stops![0.0238: 0x2B2927, 0.0714: 0xEE8F7B, 0.119: 0xDC765F, 0.2143: 0xEA7358,
                0.2619: 0xDB7E69, 0.3095: 0xE76C52, 0.4048: 0xEC6E52, 0.4524: 0xE25D42,
                0.5476: 0x817F7D, 0.5952: 0x848280, 0.6429: 0x898785, 0.6905: 0x8A8886,
                0.7381: 0xF7866B, 0.7857: 0xA8A6A4, 0.8333: 0xAFADAB, 0.881: 0xFAAFA0,
                0.9286: 0xCBC9C6, 0.9762: 0x343331],
            across: stops![0.0238: 0x1D1C1A, 0.0714: 0xEC866D, 0.119: 0xEF6447, 0.1667: 0xF56549,
                0.2619: 0xE27661, 0.3571: 0xE77762, 0.4524: 0x989694, 0.5: 0x9A9896,
                0.5952: 0xEA8570, 0.6429: 0xEA7661, 0.7381: 0xE76D53, 0.8333: 0xF66549,
                0.881: 0xEF6449, 0.9286: 0xF0816B, 0.9762: 0x1D1C1A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x03, 0x02, 0x02),
            down: stops![0.0238: 0x000000, 0.0714: 0xBD2A2A, 0.119: 0xE94E4E, 0.2143: 0xD23A3A,
                0.3571: 0xC33030, 0.4048: 0xB52525, 0.4524: 0x991212, 0.8333: 0x981212,
                0.881: 0xA11818, 0.9286: 0xF95959, 0.9762: 0x080706],
            across: stops![0.0238: 0x030202, 0.0714: 0xBC2A2A, 0.119: 0x9C1923, 0.1667: 0x9C1818,
                0.2143: 0x9C1818, 0.2619: 0xA11925, 0.3095: 0x9C1818, 0.3571: 0x9C1818,
                0.4048: 0xA11925, 0.4524: 0xAF2127, 0.5476: 0xAF2127, 0.5952: 0xA11925,
                0.6429: 0x9C1818, 0.6905: 0x9C1818, 0.7381: 0xA11925, 0.7857: 0x9C1818,
                0.8333: 0x9C1818, 0.881: 0x9C1523, 0.9286: 0xBC2A2A, 0.9762: 0x010000],
            mark: Some(Color::rgb(0xDD, 0x98, 0x87)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x00, 0x00),
            down: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            across: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x131210, 0.05: 0x63615F, 0.0833: 0x595755, 0.5167: 0x3F3D3B,
                0.55: 0x292725, 0.95: 0x171514, 0.9833: 0x0C0A09],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x02, 0x02, 0x01),
            inner: Color::rgb(0x1F, 0x1D, 0x1C),
            down: stops![0.0167: 0x000000, 0.05: 0x1F1D1C, 0.35: 0x1F1D1C, 0.5167: 0x171513,
                0.55: 0x010000, 0.5833: 0x020201, 0.7167: 0x010101, 0.75: 0x020201,
                0.9833: 0x020201],
            across: stops![0.0051: 0x0A0907, 0.9242: 0x0A0907, 0.9343: 0x161413, 0.9444: 0x12110F,
                0.9545: 0x161413, 0.9747: 0x1A1917, 0.9848: 0x2A2826, 0.9949: 0x1D1C1A],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x42, 0x40, 0x3E),
            down: stops![0.0167: 0x42403E, 0.05: 0xFEEBD3, 0.1167: 0xBA8F59, 0.1833: 0xB58C58,
                0.2833: 0x988165, 0.3833: 0x957D60, 0.5167: 0xA38866, 0.55: 0x95692E,
                0.65: 0xA4783D, 0.7833: 0xAC7A38, 0.9167: 0xA36F25, 0.95: 0xA2712E,
                0.9833: 0x9B6A24],
            across: stops![0.0051: 0x806645, 0.0152: 0x836745, 0.0253: 0x876E50, 0.0556: 0x886B48,
                0.096: 0x92724A, 0.1061: 0xA17D50, 0.7727: 0xA17D50, 0.9343: 0x846947,
                0.9444: 0x7F633E, 0.9545: 0x7B664D, 0.9646: 0x695741, 0.9747: 0x5B4D3C,
                0.9848: 0x735E44, 0.9949: 0x3E3C3A],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x27, 0x26, 0x24),
            down: stops![0.0167: 0x272624, 0.05: 0x463218, 0.0833: 0x766045, 0.2833: 0x5B4323,
                0.5167: 0x4C3517, 0.55: 0x372306, 0.7833: 0x362104, 0.8833: 0x412905,
                0.9833: 0x583908],
            across: stops![0.0051: 0x4D3412, 0.9343: 0x4E3615, 0.9646: 0x2D2C2A, 0.9747: 0x302F2D,
                0.9848: 0x2B2A28, 0.9949: 0x363433],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x595755, 0.06: 0x474543, 0.1: 0x666462, 0.14: 0x5D5B59,
                0.46: 0x4A4947, 0.5: 0x444341, 0.54: 0x353331, 0.58: 0x31302E, 0.9: 0x1F1E1C,
                0.94: 0x131210, 0.98: 0x030202],
            across: stops![0.0192: 0x3F3D3B, 0.0577: 0x292826, 0.0962: 0x444341, 0.9038: 0x444341,
                0.9423: 0x292826, 0.9808: 0x3F3D3B],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x595755, 0.06: 0x333230, 0.1: 0x4E4C4A, 0.14: 0x43413F,
                0.46: 0x312F2D, 0.54: 0x1D1B19, 0.62: 0x151312, 0.9: 0x080706, 0.94: 0x030302,
                0.98: 0x030202],
            across: stops![0.0192: 0x3F3D3B, 0.0577: 0x1B1918, 0.0962: 0x292826, 0.9038: 0x292826,
                0.9423: 0x1B1918, 0.9808: 0x3F3D3B],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x754E14, 0.06: 0x010000, 0.1: 0x151311, 0.14: 0x3B270C,
                0.38: 0x131210, 0.5: 0x100F0D, 0.54: 0x060504, 0.86: 0x050403, 0.94: 0x0E0C0B,
                0.98: 0x774F14],
            across: stops![0.0192: 0x52370F, 0.0577: 0x010101, 0.0962: 0x0D0B0A, 0.1346: 0x100F0D,
                0.8654: 0x100F0D, 0.9038: 0x0D0B0A, 0.9423: 0x010101, 0.9808: 0x52370F],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x754E14, 0.06: 0x010100, 0.1: 0x432D0D, 0.14: 0x6D4913,
                0.3: 0x5F3F11, 0.46: 0x573A10, 0.5: 0x53370F, 0.54: 0x3D280C, 0.7: 0x3E290C,
                0.86: 0x33220A, 0.94: 0x422C0D, 0.98: 0xB57B26],
            across: stops![0.0192: 0x52370F, 0.0577: 0x030202, 0.0962: 0x12110F, 0.1346: 0x161513,
                0.3654: 0x3C270C, 0.5192: 0x452E0D, 0.6731: 0x3C270C, 0.8269: 0x281B08,
                0.9038: 0x151311, 0.9423: 0x040303, 0.9808: 0x52370F],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x000000, 0.05: 0x1F1D1C, 0.2833: 0x1F1D1C, 0.45: 0x171513,
                0.4833: 0x010000, 0.5833: 0x010000, 0.6167: 0x020201, 0.75: 0x010101,
                0.7833: 0x020201, 0.9833: 0x020201],
            across: stops![0.125: 0x000000, 0.375: 0x020201, 0.875: 0x020201],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xD5DEEC, 0.1522: 0xF9FDFF, 0.1957: 0xF3F8FF,
                0.2391: 0xFDFEFE, 0.5435: 0xE3EBF3, 0.6304: 0xC7D5E7, 0.8478: 0xA6B8CF,
                0.8913: 0x90A8CD, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0xBCCBE2, 0.0467: 0xEFF2F8, 0.9533: 0xEFF2F8,
                0.9667: 0xBCCBE2, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xF5E8A1, 0.1522: 0xEFCF86, 0.1957: 0xFDFEFE,
                0.5: 0xE9F1F5, 0.5435: 0xE3EBF3, 0.6304: 0xC7D5E7, 0.8043: 0xABBDD3,
                0.8478: 0xF1B860, 0.8913: 0xDA7926, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0xEAB96D, 0.0467: 0xF1D78F, 0.06: 0xEBF2F6,
                0.94: 0xEBF2F6, 0.9533: 0xF1D78F, 0.9667: 0xE9BA6E, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0xF8, 0xFB, 0xFF), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xD5DEEC, 0.1522: 0x7792BA, 0.1957: 0xA6B8CF,
                0.413: 0xC7D5E7, 0.5: 0xE3EBF3, 0.8043: 0xFDFEFE, 0.8478: 0xF3F8FF,
                0.8913: 0xF9FDFF, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0x7792BA, 0.0467: 0xD9E3EF, 0.9533: 0xD9E3EF,
                0.9667: 0x7791B9, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0652: 0xC6C5C9, 0.1087: 0xFFFFFF, 0.8913: 0xFFFFFF, 0.9348: 0xC6C5C9],
            across: stops![0.02: 0xC6C5C9, 0.0333: 0xFFFFFF, 0.9667: 0xFFFFFF, 0.98: 0xC6C5C9],
            ..Face::BLANK
        },
        default: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x7E520C, 0.1087: 0xDDB078, 0.1522: 0xD3B289, 0.1957: 0xF3F8FF,
                0.2391: 0xFDFEFE, 0.5435: 0xE3EBF3, 0.587: 0xE6D8C8, 0.8043: 0xCCB79F,
                0.8478: 0xA9752C, 0.8913: 0x956105, 0.9348: 0x7E520C],
            across: stops![0.02: 0x7E520C, 0.0333: 0xC0893E, 0.0467: 0xC19A6A, 0.06: 0xEBF2F6,
                0.94: 0xEBF2F6, 0.9533: 0xC19A6A, 0.9667: 0xC0893E, 0.98: 0x7E520C],
            ..Face::BLANK
        },
    },
    check_box: CheckBoxFaces {
        normal: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8, 0x1C5180],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x1C5180, 0xB7B7AD, 0xE6E5D6, 0x1C5180],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0385: 0xC6C5C9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC6C5C9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8,
                0x1C5180],
            mark: Some(Color::rgb(0x21, 0xA1, 0x21)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            mark: Some(Color::rgb(0xFB, 0xCF, 0x78)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x1C5180, 0xB7B7AD, 0xE6E5D6,
                0x1C5180],
            mark: Some(Color::rgb(0x1C, 0x86, 0x1A)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0385: 0xC6C5C9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC6C5C9],
            mark: Some(Color::rgb(0xC6, 0xC5, 0xC9)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8,
                0x1C5180],
            mark: Some(Color::rgb(0x73, 0xC1, 0x72)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            mark: Some(Color::rgb(0x21, 0xA1, 0x21)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x1E5381, 0x6889A6, 0xE0E0DB, 0xF5F5F4, 0x7091AF,
                0x1E5581],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![0.0385: 0x1E5382, 0.1154: 0x708883, 0.1923: 0xFCD084, 0.2692: 0xF6D198,
                0.3462: 0xF9CB90, 0.4231: 0xF1C08C, 0.5: 0xF1EBD4, 0.5769: 0xF1BB82,
                0.6538: 0xF8C274, 0.7308: 0xF3C577, 0.8077: 0xF9B94E, 0.8846: 0x6F7A66,
                0.9615: 0x1E5581],
            mark: Some(Color::rgb(0xF1, 0xEF, 0xDF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x1E5382, 0x5C7D96, 0xB7B7B1, 0xD2D1C5,
                0xDFDDCF, 0x6B8BA3, 0x1E5581],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC6C5C9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x1E5381, 0x6889A6, 0xE0E0DB, 0xF5F5F4,
                0x7091AF, 0x1E5581],
            mark: Some(Color::rgb(0x4D, 0xC3, 0x4A)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![0.0385: 0x1E5382, 0.1154: 0x708883, 0.1923: 0xFCD084, 0.2692: 0xF6D198,
                0.3462: 0xF2DF9C, 0.4231: 0xF1D99C, 0.5: 0xF1EBD4, 0.5769: 0xF1D797,
                0.7308: 0xF5C271, 0.8077: 0xF9B94E, 0.8846: 0x6F7A66, 0.9615: 0x1E5581],
            mark: Some(Color::rgb(0x4D, 0xC2, 0x48)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x1E5382, 0x5C7D96, 0xB7B7B1, 0xD2D1C5,
                0xDFDDCF, 0x6B8BA3, 0x1E5581],
            mark: Some(Color::rgb(0x49, 0xBB, 0x45)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![ramps::RADIO_DISABLED_CHECKED_DOWN; 0xC6C5C9],
            mark: Some(Color::rgb(0xC6, 0xC5, 0xC9)),
            ..Face::BLANK
        },
    },
    group_box: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    scroll_arrow_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xA5B9D1, 0.0882: 0xFFFFFF, 0.1471: 0xFFFFFF, 0.2059: 0xFBFCFF,
                0.3824: 0xD3E7FF, 0.5588: 0xBDD1E9, 0.8529: 0xBCD0E8, 0.9118: 0xCADEF6,
                0.9706: 0x8EA2BA],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x8599B1, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.3824: 0xF9FBFF, 0.5: 0xD3E7FF,
                0.6176: 0xC3D7EF, 0.8529: 0xC1D5ED, 0.9118: 0xCADEF6, 0.9706: 0x52667E],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x52667E, 0.0882: 0xF2F7FF, 0.1471: 0xB3C7DF, 0.2647: 0xD2E6FE,
                0.3824: 0xFFFFFF, 0.8529: 0xFFFFFF, 0.9118: 0xA0B4CC, 0.9706: 0x52667E],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xC3D7EF,
                0.8529: 0xC3D7EF, 0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE1, 0xEE, 0xFF),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xE7F1FF, 0.1471: 0xF2F7FF, 0.3235: 0xE7F1FF,
                0.7353: 0xDFEDFF, 0.8529: 0xD3E7FF, 0.9118: 0xFFFFFF, 0.9706: 0xB9CDE5],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0xFFFFFF, 0.1471: 0xE2EFFF, 0.2059: 0xEFF6FF,
                0.2647: 0xEEF5FF, 0.7941: 0xDFEDFF, 0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF,
                0.9706: 0xC5D9F1],
            ..Face::BLANK
        },
    },
    scroll_arrow_left: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0xA4B8D0, 0.1471: 0xFFFFFF, 0.2059: 0xFFFFFF,
                0.2647: 0xFBFCFF, 0.4412: 0xD3E7FF, 0.6176: 0xBDD1E9, 0.8529: 0xBCD0E8,
                0.9118: 0xCADEF6, 0.9706: 0x8EA2BA],
            across: stops![0.0294: 0x8599B1, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.4412: 0xF9FBFF,
                0.5588: 0xD3E7FF, 0.6765: 0xC3D7EF, 0.8529: 0xC1D5ED, 0.9118: 0xCADEF6,
                0.9706: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xF2F7FF, 0.2059: 0xB3C7DF,
                0.3235: 0xCEE2FA, 0.4412: 0xFCFDFF, 0.8529: 0xFFFFFF, 0.9118: 0xA0B4CC,
                0.9706: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.1471: 0xB3C7DF, 0.8529: 0xB3C7DF,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE1, 0xEE, 0xFF),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0xFFFFFF, 0.1471: 0xE2EFFF, 0.2059: 0xEFF6FF,
                0.2647: 0xEEF5FF, 0.7353: 0xE1EEFF, 0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xE7F1FF, 0.1471: 0xF2F7FF, 0.7353: 0xE2EFFF,
                0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF, 0.9706: 0xCDE1F9],
            ..Face::BLANK
        },
    },
    scroll_thumb_v: LitGreyedFaces {
        normal: Face {
            down: stops![0.0227: 0xA7BBD3, 0.0682: 0xFFFFFF, 0.1136: 0xDDECFF, 0.8864: 0xDCEBFF,
                0.9318: 0xC1D5ED, 0.9773: 0x8EA2BA],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x8599B1, 0.1471: 0xFFFFFF, 0.2647: 0xE2EFFF,
                0.4412: 0xDCEBFF, 0.5: 0xD2E6FE, 0.7941: 0xBDD1E9, 0.8529: 0xBED2EA,
                0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0x52667E, 0.0682: 0xFFFFFF, 0.1136: 0xE2EFFF, 0.8864: 0xE4EFFF,
                0.9318: 0xC4D8F0, 0.9773: 0x52667E],
            across: stops![0.0294: 0xE4EFFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xFEFEFF,
                0.2647: 0xEFF6FF, 0.5: 0xD7E8FF, 0.7941: 0xBBCFE7, 0.8529: 0xBDD1E9,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0x364A62, 0.0682: 0xFFFFFF, 0.1136: 0xC4D8F0, 0.8864: 0xC4D8F0,
                0.9318: 0xA0B4CC, 0.9773: 0x364A62],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x364A62, 0.1471: 0xFFFFFF, 0.2059: 0xB7CBE3,
                0.4412: 0xC4D8F0, 0.5588: 0xDFEDFF, 0.6176: 0xDFEDFF, 0.7941: 0xFCFDFF,
                0.9118: 0xFFFFFF, 0.9706: 0x364A62],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xDF, 0xED, 0xFF),
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xDAEAFF, 0.1136: 0xE9F2FF, 0.8409: 0xE4EFFF,
                0.8864: 0xD2E6FE, 0.9318: 0xFFFFFF, 0.9773: 0xADC1D9],
            across: stops![0.0294: 0xDFEDFF, 0.0882: 0xFFFFFF, 0.1471: 0xD4E7FF, 0.2059: 0xE5F0FF,
                0.3235: 0xE5F0FF, 0.6176: 0xE1EEFF, 0.8529: 0xD2E6FE, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0xA7BBD3, 0.1471: 0xFFFFFF, 0.2647: 0xE2EFFF,
                0.4412: 0xDCEBFF, 0.5: 0xD2E6FE, 0.7353: 0xBFD3EB, 0.8529: 0xBED2EA,
                0.9118: 0xB8CCE4, 0.9706: 0x8EA2BA],
            across: stops![0.0227: 0x8599B1, 0.0682: 0xFFFFFF, 0.1136: 0xDDECFF, 0.1591: 0xDCEBFF,
                0.8864: 0xDCEBFF, 0.9318: 0xFFFFFF, 0.9773: 0x8599B1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xFEFEFF,
                0.2647: 0xEFF6FF, 0.5: 0xD7E8FF, 0.7353: 0xBED2EA, 0.9118: 0xB5C9E1,
                0.9706: 0x52667E],
            across: stops![0.0227: 0x52667E, 0.0682: 0xFFFFFF, 0.1136: 0xE4EFFF, 0.1591: 0xE2EFFF,
                0.8864: 0xE2EFFF, 0.9318: 0xFFFFFF, 0.9773: 0x52667E],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0x364A62, 0.1471: 0xF2F7FF, 0.2059: 0xB7CBE3,
                0.4412: 0xC4D8F0, 0.5588: 0xDFEDFF, 0.6176: 0xDFEDFF, 0.8529: 0xFFFFFF,
                0.9118: 0xA0B4CC, 0.9706: 0x364A62],
            across: stops![0.0227: 0x364A62, 0.0682: 0xFFFFFF, 0.1136: 0xC4D8F0, 0.8864: 0xC4D8F0,
                0.9318: 0xFFFFFF, 0.9773: 0x364A62],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xDF, 0xED, 0xFF),
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0xFFFFFF, 0.1471: 0xD4E7FF, 0.2059: 0xE5F0FF,
                0.3235: 0xE5F0FF, 0.6176: 0xE1EEFF, 0.8529: 0xD2E6FE, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xDAEAFF, 0.1136: 0xE9F2FF, 0.8409: 0xE4EFFF,
                0.8864: 0xD2E6FE, 0.9318: 0xFFFFFF, 0.9773: 0xADC1D9],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8397AF], ..Face::BLANK },
        hot: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8397AF], ..Face::BLANK },
        disabled: None,
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xB4C8E0, 0.0882: 0xC6DAF2, 0.3824: 0xD3E7FF, 0.5588: 0xE7F1FF,
                0.7941: 0xF2F7FF, 0.9118: 0xF2F7FF, 0.9706: 0xB4C8E0],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0xF9FBFF, 0.9118: 0xF9FBFF, 0.9706: 0xE1EEFF],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            inner: Color::rgb(0xF9, 0xFB, 0xFF),
            halo: None,
            down: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xF6F9FF],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xF2, 0xF7, 0xFF),
            inner: Color::rgb(0xF2, 0xF7, 0xFF),
            halo: None,
            down: stops![0.0294: 0xB4C8E0, 0.0882: 0xC6DAF2, 0.3824: 0xD3E7FF, 0.5588: 0xE7F1FF,
                0.7941: 0xF2F7FF, 0.9118: 0xF2F7FF, 0.9706: 0xB4C8E0],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xEAF3FF],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            inner: Color::rgb(0xF9, 0xFB, 0xFF),
            halo: None,
            down: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xF6F9FF],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0xA7, 0xA6, 0xAA), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC9, 0xC7, 0xBA),
            inner: Color::rgb(0xF5, 0xF4, 0xEA),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xA4B8D0, 0.0789: 0xFFFFFF, 0.1316: 0xFFFFFF, 0.2368: 0xEEF5FF,
                0.2895: 0xEEF5FF, 0.3947: 0xD3E7FF, 0.6053: 0xBDD1E9, 0.8684: 0xBCD0E8,
                0.9211: 0xCADEF6, 0.9737: 0x8EA2BA],
            across: stops![0.0294: 0x8599B1, 0.0882: 0xFFFFFF, 0.1471: 0xBCD0E8, 0.8529: 0xBCD0E8,
                0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x52667E, 0.0789: 0xFFFFFF, 0.3421: 0xFFFFFF, 0.3947: 0xF9FBFF,
                0.4474: 0xE7F1FF, 0.5: 0xE7F1FF, 0.5526: 0xD3E7FF, 0.6579: 0xC3D7EF,
                0.8684: 0xC1D5ED, 0.9211: 0xCADEF6, 0.9737: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.1471: 0xC1D5ED, 0.8529: 0xC1D5ED,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x364A62, 0.0789: 0xF2F7FF, 0.1316: 0xB3C7DF, 0.2368: 0xCEE2FA,
                0.2895: 0xCEE2FA, 0.3947: 0xFCFDFF, 0.4474: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0xA0B4CC, 0.9737: 0x364A62],
            across: stops![0.0294: 0x364A62, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x364A62],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xD5, 0xE7, 0xFF),
            down: stops![0.0263: 0xFFFFFF, 0.0789: 0xE2EFFF, 0.1316: 0xEFF6FF, 0.8158: 0xE1EEFF,
                0.9211: 0xD5E7FF, 0.9737: 0xFFFFFF],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xD3E7FF, 0.1471: 0xE1EEFF, 0.2059: 0xE2EFFF,
                0.5: 0xE1EEFF, 0.9118: 0xD3E7FF, 0.9706: 0xFFFFFF],
            mark: Some(Color::rgb(0xC9, 0xC9, 0xC2)),
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0x91, 0xA5, 0xBD),
            down: stops![0.0833: 0xFFFFFF, 0.3056: 0xFFFFFF, 0.5278: 0xE1EEFF, 0.5833: 0xE1EEFF,
                0.6389: 0xD8E9FF, 0.6944: 0xD0E4FC, 0.75: 0xCDE1F9, 0.9722: 0xB0C4DC],
            across: stops![0.0: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x8D, 0xA1, 0xB9),
            down: stops![0.0833: 0xFFC83C, 0.1666: 0xFFC73C, 0.1667: 0xFFFFFF, 0.3056: 0xFFFFFF,
                0.4722: 0xF2F7FF, 0.5278: 0xEAF3FF, 0.6389: 0xE7F1FF, 0.6944: 0xDFEDFF,
                0.8056: 0xD7E8FF, 0.8611: 0xCFE3FB, 0.9722: 0xC6DAF2],
            across: stops![0.0: 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x87, 0x9B, 0xB3),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xFFC83C, 0xFFC73C, 0xFBFCFF, 0xFBFCFF],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
    },
    tab_pane: RestFaces {
        normal: Face {
            rim: Color::rgb(0x87, 0x9B, 0xB3),
            inner: Color::rgb(0xFB, 0xFC, 0xFF),
            down: stops![0.0: 0xFBFCFF, 1.0: 0xF3F5FB],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xC6C5C9, 0xE4E2E7],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x686868, 0xBEBEBE, 0xEFEFEF, 0xFFFFFF,
            0xFFFFFF, 0xEFEFEF, 0x686868],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x906529, 0.2143: 0xD2A671, 0.3571: 0xD4994A, 0.5: 0xF2A118,
            0.6429: 0xFEAC2E, 0.7857: 0xFFAD2F, 0.9286: 0x906529],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9D9C99, 0xF2F1E9, 0xF0EDE0, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x66CE65, 0.1667: 0x21B81F],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x1A, 0x91, 0x18)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0xFBCB74, 0.1667: 0xF9B435],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0xC4, 0x8E, 0x2A)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x66B65C, 0.1667: 0x229512],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x1B, 0x75, 0x0E)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD6, 0xD4, 0xC6),
            down: stops![0.0238: 0xD6D4C6, 0.119: 0xCECCC0, 0.1667: 0xF5F4EA],
            across: stops![ramps::TRACKBAR_THUMB_DISABLED_ACROSS; 0xD6D4C6, 0xF7F6EE, 0xF5F4EA,
                0xE3E2D9, 0xBFBCAD],
            ..Face::BLANK
        },
    },
    trackbar_track_v: Face {
        across: stops![ramps::TRACKBAR_TRACK_V_NORMAL_ACROSS; 0x989794, 0xECEBE4, 0xF3F2EA,
            0xFEFEFE],
        ..Face::BLANK
    },
    trackbar_thumb_v: LitFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB5C4CD, 0x66D366, 0x48CB46,
                0xD4D3E0, 0xD4D3E0, 0x1FAE1D, 0x1C9A1A, 0x778892],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB5C4CD, 0xFBCB74, 0xFAC158,
                0xD4D3E0, 0xD4D3E0, 0xE2A330, 0xC8912B, 0x778892],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB5C4CD, 0x66B65C, 0x48A73B,
                0xD4D3E0, 0xD4D3E0, 0x1F8710, 0x1C7A0F, 0x778892],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xA4B8D0, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xD3E7FF,
                0.5625: 0xBCD0E8, 0.6875: 0xBCD0E8, 0.8125: 0xCADEF6, 0.9375: 0x8EA2BA],
            across: stops![0.0333: 0x8599B1, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xE7F1FF,
                0.5625: 0xC1D5ED, 0.8125: 0xCADEF6, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xF2F7FF, 0.3125: 0xB3C7DF, 0.4375: 0xFCFDFF,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0xA0B4CC, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC8DCF4, 0.1667: 0xF2F7FF, 0.8333: 0xF2F7FF,
                0.9: 0xC8DCF4, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD7, 0xE8, 0xFF),
            inner: Color::rgb(0xDD, 0xEC, 0xFF),
            down: stops![0.0625: 0xDFEDFF, 0.1875: 0xEAF3FF, 0.9375: 0xE5F0FF],
            across: stops![0.0333: 0xE7F1FF, 0.1: 0xF2F7FF, 0.2333: 0xEAF3FF, 0.8333: 0xE2EFFF,
                0.9667: 0xD5E7FF],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xA4B8D0, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xEEF5FF,
                0.6875: 0xBCD0E8, 0.8125: 0xCADEF6, 0.9375: 0x8EA2BA],
            across: stops![0.0333: 0x8599B1, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xFFFFFF, 0.5625: 0xFFFFFF, 0.6875: 0xC1D5ED,
                0.8125: 0xCADEF6, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xF2F7FF, 0.3125: 0xB3C7DF, 0.5625: 0xCEE2FA,
                0.6875: 0xFFFFFF, 0.8125: 0xA0B4CC, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC8DCF4, 0.1667: 0xF2F7FF, 0.8333: 0xF2F7FF,
                0.9: 0xC8DCF4, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD5, 0xE7, 0xFF),
            inner: Color::rgb(0xDD, 0xEC, 0xFF),
            down: stops![0.0625: 0xE7F1FF, 0.8125: 0xDFEDFF, 0.9375: 0xD5E7FF],
            across: stops![0.0333: 0xD7E8FF, 0.1: 0xE5F0FF, 0.5: 0xDDECFF, 0.6333: 0xDDECFF,
                0.7: 0xE5F0FF, 0.9667: 0xD5E7FF],
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x2C, 0x2A, 0x29),
            down: stops![0.0238: 0x2C2A29, 0.0714: 0x5F5D5B, 0.119: 0x514F4D, 0.4048: 0x42413F,
                0.4524: 0x353331, 0.5476: 0x292826, 0.6429: 0x292725, 0.8333: 0x373634,
                0.9286: 0x666462, 0.9762: 0x110F0E],
            across: stops![0.0238: 0x1E1C1B, 0.0714: 0x4A4947, 0.119: 0x373634, 0.3571: 0x333230,
                0.4048: 0x333230, 0.4524: 0x43413F, 0.5: 0x444240, 0.6429: 0x33312F,
                0.881: 0x373634, 0.9286: 0x4A4947, 0.9762: 0x1E1C1B],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2C, 0x2A, 0x29),
            down: stops![0.0238: 0x2D2B29, 0.0714: 0x605E5C, 0.119: 0x555351, 0.2143: 0x504F4D,
                0.4048: 0x53514F, 0.4524: 0x494745, 0.5952: 0x494846, 0.6905: 0x575553,
                0.7381: 0x565553, 0.8333: 0x62615F, 0.9286: 0x898785, 0.9762: 0x302E2C],
            across: stops![0.0238: 0x211F1D, 0.0714: 0x52504E, 0.119: 0x464442, 0.4048: 0x6D6B69,
                0.5: 0x6D6B69, 0.5952: 0x757471, 0.6429: 0x666462, 0.7381: 0x545250,
                0.881: 0x464442, 0.9286: 0x52514F, 0.9762: 0x211F1D],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x03, 0x02, 0x02),
            down: stops![0.0238: 0x000000, 0.119: 0x262422, 0.2619: 0x151312, 0.4048: 0x0B0A08,
                0.4524: 0x030302, 0.8333: 0x030202, 0.881: 0x050403, 0.9286: 0x2A2927,
                0.9762: 0x090807],
            across: stops![0.0238: 0x030202, 0.0714: 0x0E0D0B, 0.1667: 0x050403, 0.3095: 0x040303,
                0.4048: 0x040303, 0.4524: 0x0C0A09, 0.6429: 0x040303, 0.8333: 0x050403,
                0.9286: 0x0E0D0B, 0.9762: 0x010100],
            mark: Some(Color::rgb(0xAC, 0xAA, 0xA7)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x00, 0x00),
            down: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            across: stops![0.0238: 0x010000, 0.0714: 0x242220, 0.119: 0x020201, 0.881: 0x020201,
                0.9286: 0x242220, 0.9762: 0x010000],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    size_box: RestFaces {
        normal: Face {
            rim: Color::rgb(0xD6, 0xD5, 0xD9),
            inner: Color::rgb(0xD6, 0xD5, 0xD9),
            down: stops![ramps::SIZE_BOX_NORMAL_DOWN; 0xD6D5D9, 0xD6D5D9, 0xFFFFFF, 0xD6D5D9,
                0xD6D5D9, 0xFFFFFF, 0xD6D5D9, 0xD6D5D9, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    toolbar_button: ToolbarFaces {
        hot: Face {
            rim: Color::rgb(0xCD, 0xCC, 0xD0),
            down: stops![0.0132: 0xCDCCD0, 0.0395: 0xFEFEFF, 0.2237: 0xF5F4F8, 0.8816: 0xF0EFF3,
                0.9868: 0xCDCCD0],
            across: stops![0.0556: 0xCDCCD0, 0.1667: 0xF4F3F7, 0.7222: 0xEDECF0, 0.8333: 0xE5E4E8,
                0.9444: 0xCDCCD0],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x9C, 0x9B, 0x9F),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x9C9B9F, 0xDAD9DD, 0xE5E4E8, 0xDEDDE1,
                0xEAE9ED, 0x9C9B9F],
            across: stops![0.0556: 0x9C9B9F, 0.1667: 0xDCDBDF, 0.8333: 0xE3E2E6, 0.9444: 0x9C9B9F],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x92, 0x91, 0x95),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x929195, 0xFFFFFF, 0xFFFFFF,
                0x929195],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x929195, 0xFFFFFF, 0xFFFFFF,
                0x929195],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x92, 0x91, 0x95),
            down: stops![0.0132: 0x929195, 0.0395: 0xFFFFFF, 0.8816: 0xFEFEFF, 0.9079: 0xFAF9FD,
                0.9605: 0xDFDEE2, 0.9868: 0x929195],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x929195, 0xFEFEFF, 0xFDFDFF,
                0xF0EFF3, 0x929195],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xD6, 0xD5, 0xD9),
            inner: Color::rgb(0xE4, 0xE2, 0xE7),
            down: stops![0.0385: 0xEEEDF0, 0.8846: 0xEEEDF0, 0.9615: 0xD6D5D9],
            across: stops![0.0016: 0xF8F8F9, 0.9984: 0xE4E2E7],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xD6D5D9, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    header_item: LitFaces {
        normal: Face {
            down: stops![0.025: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xDEDEDF],
            across: stops![0.0278: 0xFFFFFF, 0.9167: 0xFFFFFF, 0.9722: 0xD6D5D9],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFFFFFF, 0.775: 0xFFFFFF, 0.825: 0xF9B119, 0.875: 0xFAC746,
                0.925: 0xF9B119, 0.975: 0xDEDEDF],
            across: stops![0.0278: 0xFFFFFF, 0.9167: 0xFFFFFF, 0.9722: 0xD6D5D9],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB4, 0xB7, 0xBC),
            down: stops![0.025: 0xC3C6CB, 0.125: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xB4B7BC],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xDEDEDF],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0xDCDFE4, 0.1087: 0xF0F3F8, 0.9783: 0xF0F3F8],
            across: stops![0.0074: 0xF0F3F8],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces { normal: Face { across: stops![0.5: 0xD6D5D9], ..Face::BLANK } },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0x8C, 0x8A, 0x88),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x8D8B89, 0x504F4D],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0x2D, 0x2C, 0x2A),
            down: stops![0.0217: 0x2D2C2A, 0.0652: 0x7D7B79, 0.1087: 0x706F6C, 0.1957: 0x6A6866,
                0.5: 0x5C5A58, 0.5435: 0x444341, 0.9783: 0x363432],
            across: stops![0.0027: 0x2D2C2A, 0.0081: 0x444341, 0.9919: 0x444341, 0.9973: 0x2D2C2A],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0x2D, 0x2C, 0x2A),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0x2D2C2A, 0xFFFFFF, 0x2D2C2A],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0x2D, 0x2C, 0x2A),
        inner: Color::rgb(0x37, 0x35, 0x34),
        mark: Some(Color::rgb(0xCC, 0xCA, 0xC7)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0x2D, 0x2C, 0x2A),
        inner: Color::rgb(0x37, 0x35, 0x34),
        mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xA7, 0xA6, 0xAA),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xF8F8F9, 0xE4E2E7],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xCD, 0xCC, 0xD0),
        down: stops![0.0294: 0xCDCCD0, 0.0882: 0xFEFEFF, 0.7353: 0xF0EFF3, 0.9706: 0xCDCCD0],
        across: stops![0.025: 0xCDCCD0, 0.075: 0xF3F2F6, 0.825: 0xF1F0F4, 0.925: 0xE4E3E7,
            0.975: 0xCDCCD0],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x9C, 0x9B, 0x9F),
        down: stops![0.0294: 0x9C9B9F, 0.0882: 0xDAD9DD, 0.1471: 0xE1E0E4, 0.7353: 0xDEDDE1,
            0.9118: 0xEAE9ED, 0.9706: 0x9C9B9F],
        across: stops![0.025: 0x9C9B9F, 0.075: 0xDCDBDF, 0.925: 0xE3E2E6, 0.975: 0x9C9B9F],
        ..Face::BLANK
    },
    places_bar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE3, 0xE2, 0xE6),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![ramps::PLACES_BAR_NORMAL_DOWN; 0xE3E2E6, 0xFFFFFF, 0xF8F7FB, 0xF8F7FB,
                0xFFFFFF, 0xC6C5C9],
            ..Face::BLANK
        },
    },
    tray_arrow: ArrowRecipe {
        radius: 9.5,
        rim_width: 1.0,
        rim: [Color::rgb(0x3A, 0x38, 0x36), Color::rgb(0x16, 0x14, 0x12)],
        rim_axis: DOWN,
        shading: Shading::Banded {
            ring: Some(7.5),
            gloss: (5.2, 1.8, -6.0),
            glow: (5.5, 3.0, 5.0),
        },
        chevron: FINE,
        states: [
            banded(
                [Color::rgb(0x41, 0x40, 0x3E), Color::rgb(0x2C, 0x2A, 0x28)],
                Color::rgb(0x4C, 0x4A, 0x48),
                Color::rgb(0x48, 0x46, 0x44),
                Color::rgb(0x05, 0x04, 0x03),
                Color::rgb(0x24, 0x22, 0x21),
                Color::rgb(0xAC, 0xAA, 0xA8),
            ),
            banded(
                [Color::rgb(0x33, 0x31, 0x30), Color::rgb(0x13, 0x12, 0x10)],
                Color::rgb(0x4C, 0x4A, 0x48),
                Color::rgb(0x48, 0x46, 0x44),
                Color::rgb(0x00, 0x00, 0x00),
                Color::rgb(0x20, 0x1E, 0x1C),
                Color::rgb(0x78, 0x76, 0x74),
            ),
            banded(
                [Color::rgb(0x26, 0x24, 0x22), Color::rgb(0x10, 0x0F, 0x0D)],
                Color::rgb(0x35, 0x33, 0x31),
                Color::rgb(0x3B, 0x39, 0x37),
                Color::rgb(0x00, 0x00, 0x00),
                Color::rgb(0x20, 0x1E, 0x1C),
                Color::rgb(0x78, 0x76, 0x74),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0x6E6C6A, 0.08: 0x5A5856, 0.5: 0x3E3C3A, 0.92: 0x1E1C1A, 1.0: 0x0D0B0A],
        edge: Color::rgb(0x24, 0x22, 0x1F),
        accent: Color::rgb(0xD4, 0x8C, 0x30),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x05, 0x04, 0x03),
        places: Color::rgb(0xEE, 0xEC, 0xE9),
        places_edge: Color::rgb(0xC4, 0xC0, 0xBA),
        places_ink: Color::rgb(0x3B, 0x24, 0x05),
        rule: Color::rgb(0xDB, 0xD8, 0xD3),
    },
    welcome_band: Color::rgb(0x0C, 0x0A, 0x09),
    welcome_field: Color::rgb(0x32, 0x2F, 0x2B),
    welcome_glow: Color::rgb(0x6A, 0x56, 0x38),
    welcome_rule: Color::rgb(0xD4, 0xA0, 0x60),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x4C, 0x47, 0x40),
    welcome_tile_frame: Color::rgb(0xE8, 0xE2, 0xDA),
};

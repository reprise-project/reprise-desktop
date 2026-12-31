use super::*;
use crate::theme::Color;

pub const CARBON: Scheme = Scheme {
    system: ColorScheme {
        active_title: Color::rgb(0xA4, 0x63, 0x13),
        gradient_active_title: Color::rgb(0xA4, 0x63, 0x13),
        background: Color::rgb(0x18, 0x16, 0x13),
        hilight: Color::rgb(0xA4, 0x63, 0x13),
        menu_hilight: Color::rgb(0xA4, 0x63, 0x13),
        hot_light: Color::rgb(0x3B, 0x1F, 0x00),
        menu_band: Color::rgb(0x24, 0x20, 0x1B),
        gradient_menu_band: Color::rgb(0xA4, 0x63, 0x13),
        menu_band_top: Color::rgb(0x00, 0x00, 0x00),
        ..OBSIDIAN.system
    },
    inks: Inks {
        title_shadow: Color::rgb(0x00, 0x00, 0x00),
        start_shadow: Color::rgb(0x00, 0x00, 0x00),
        group_label: Color::rgb(0x93, 0x56, 0x10),
        calendar_letters: Color::rgb(0x3B, 0x1F, 0x00),
        task_link_hot: Color::rgb(0xA4, 0x63, 0x13),
        ..OBSIDIAN.inks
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
    taskbar: Face {
        down: stops![0.0167: 0x131210, 0.05: 0x63615F, 0.0833: 0x595755, 0.5167: 0x3F3D3B,
            0.55: 0x292725, 0.95: 0x171514, 0.9833: 0x0C0A09],
        ..Face::BLANK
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
    tray_area: Face {
        down: stops![0.0167: 0x000000, 0.05: 0x1F1D1C, 0.2833: 0x1F1D1C, 0.45: 0x171513,
            0.4833: 0x010000, 0.5833: 0x010000, 0.6167: 0x020201, 0.75: 0x010101, 0.7833: 0x020201,
            0.9833: 0x020201],
        across: stops![0.125: 0x000000, 0.375: 0x020201, 0.875: 0x020201],
        ..Face::BLANK
    },
    push_button: PushButtonFaces {
        default: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x7E520C, 0.1087: 0xDDB078, 0.1522: 0xD3B289, 0.1957: 0xF3F8FF,
                0.2391: 0xFDFEFE, 0.5435: 0xE3EBF3, 0.587: 0xE6D8C8, 0.8043: 0xCCB79F,
                0.8478: 0xA9752C, 0.8913: 0x956105, 0.9348: 0x7E520C],
            across: stops![0.02: 0x7E520C, 0.0333: 0xC0893E, 0.0467: 0xC19A6A, 0.06: 0xEBF2F6,
                0.94: 0xEBF2F6, 0.9533: 0xC19A6A, 0.9667: 0xC0893E, 0.98: 0x7E520C],
            ..Face::BLANK
        },
        ..OBSIDIAN.push_button
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x906529, 0.2143: 0xD2A671, 0.3571: 0xD4994A, 0.5: 0xF2A118,
            0.6429: 0xFEAC2E, 0.7857: 0xFFAD2F, 0.9286: 0x906529],
        ..Face::BLANK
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
    task_pane: Face {
        inner: Color::rgb(0x8C, 0x8A, 0x88),
        down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x8D8B89, 0x504F4D],
        ..Face::BLANK
    },
    task_group_header: Face {
        rim: Color::rgb(0x2D, 0x2C, 0x2A),
        down: stops![0.0217: 0x2D2C2A, 0.0652: 0x7D7B79, 0.1087: 0x706F6C, 0.1957: 0x6A6866,
            0.5: 0x5C5A58, 0.5435: 0x444341, 0.9783: 0x363432],
        across: stops![0.0027: 0x2D2C2A, 0.0081: 0x444341, 0.9919: 0x444341, 0.9973: 0x2D2C2A],
        ..Face::BLANK
    },
    task_group_body: Face {
        rim: Color::rgb(0x2D, 0x2C, 0x2A),
        across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0x2D2C2A, 0xFFFFFF, 0x2D2C2A],
        ..Face::BLANK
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
            banded([0x41403E, 0x2C2A28], 0x4C4A48, 0x484644, 0x050403, 0x242221, 0xACAAA8),
            banded([0x333130, 0x131210], 0x4C4A48, 0x484644, 0x000000, 0x201E1C, 0x787674),
            banded([0x262422, 0x100F0D], 0x353331, 0x3B3937, 0x000000, 0x201E1C, 0x787674),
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
    welcome_tile_hot: Color::rgb(0x4C, 0x47, 0x40),
    welcome_tile_frame: Color::rgb(0xE8, 0xE2, 0xDA),
    ..OBSIDIAN
};

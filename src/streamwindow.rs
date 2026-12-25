//! The window a sound stream plays from, whose icon the mixer borrows (`org.reprise.Tray.WindowIcon`).

use reprisebus::tray::WindowIcon;

use crate::compositor::State;

/// A stream's process and its ancestors without `session`, the compositor and the processes above
/// it, which would name no window of the stream's.
pub fn below(lineage: Vec<i32>, session: &[i32]) -> Vec<i32> {
    lineage.into_iter().take_while(|p| !session.contains(p)).collect()
}

pub struct Shown<'a> {
    pub pid: Option<i32>,
    pub title: &'a str,
}

/// A window whose process is in a lineage, nearest first, else one titled `title`.
pub fn pick(lineages: &[Vec<i32>], title: &str, windows: &[Shown]) -> Option<usize> {
    let titled = || windows.iter().position(|w| w.title == title);
    (lineages.iter().flatten())
        .find_map(|p| windows.iter().position(|w| w.pid == Some(*p)))
        .or_else(|| (!title.is_empty()).then(titled).flatten())
}

/// As the taskbar shows it, for windows with a task button.
pub fn window_icon(state: &mut State, lineages: &[Vec<i32>], title: &str) -> Option<WindowIcon> {
    let wins: Vec<_> = state
        .windows
        .iter()
        .filter(|w| state.has_task_button(w))
        .map(|w| (w.id, w.title()))
        .collect();
    let shown: Vec<Shown> =
        wins.iter().map(|(id, title)| Shown { pid: state.client_pid(*id), title }).collect();
    let id = wins[pick(lineages, title, &shown)?].0;
    let win = state.win(id)?;
    if let Some(src) = &win.icon {
        return Some(WindowIcon::Pixels {
            width: src.width,
            height: src.height,
            pixels: src.pixels.clone(),
        });
    }
    let app_id = win.entry_app(&state.app_index);
    crate::taskbarview::app_icon_name(
        &mut state.icons,
        &state.app_index,
        &app_id,
        reprisekit::icon::ICON_SIZE,
    )
    .map(|n| WindowIcon::Named(n.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(pid: i32, title: &str) -> Shown<'_> {
        Shown { pid: Some(pid), title }
    }

    #[test]
    fn a_sandboxed_x11_windows_stream_wears_its_entrys_icon() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_titled(&mut c, "love", "Level 3", (300, 200)).id;
        let id = "giraffe_giraffe.desktop".parse().unwrap();
        let icon = "/srv/icons/giraffe.png";
        let text =
            format!("[Desktop Entry]\nType=Application\nName=Giraffe\nExec=giraffe\nIcon={icon}\n");
        h.state.app_index = vec![reprisefs::apps::parse_desktop(&text, &id).unwrap()];
        h.state.win_mut(w).unwrap().x11_sandbox = reprisefs::apps::AppId::new("giraffe_giraffe");
        let got = window_icon(&mut h.state, &[], "Level 3");
        assert!(matches!(got, Some(WindowIcon::Named(n)) if n == icon));
    }

    #[test]
    fn a_child_process_finds_the_window_of_its_ancestor() {
        // 4312 the audio process, 4000 the browser, 900 the compositor, 800 the session above it.
        let chain = below(vec![4312, 4000, 900, 800], &[900, 800]);
        let windows = [win(900, "Desktop"), win(77, "Brave"), win(4000, "New Tab - Brave")];
        assert_eq!(pick(std::slice::from_ref(&chain), "Brave", &windows), Some(2));
        assert_eq!(pick(&[chain], "", &windows[..1]), None, "the session names no window");
    }

    #[test]
    fn the_title_serves_when_no_process_matches() {
        let windows = [win(10, "World of Warcraft Launcher"), win(11, "World of Warcraft")];
        assert_eq!(pick(&[vec![99]], "World of Warcraft", &windows), Some(1));
        assert_eq!(pick(&[vec![99]], "", &[win(12, "")]), None, "an empty title matches nothing");
    }
}

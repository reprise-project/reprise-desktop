//! What a process is for, read off its arguments, for the Applications tree to show after its
//! name. A Chromium or Electron child names its role in `--type` (and a utility its service in
//! `--utility-sub-type`); any other process offers a [`hint`](reprisefs::cmdline::hint), shown
//! only where siblings share a name and the hints tell them apart.

use reprisefs::cmdline::clean;
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Renderer,
    Extension,
    Gpu,
    Zygote,
    CrashReporter,
    Utility,
    Network,
    Storage,
    Audio,
    VideoCapture,
    /// A type or service none of the above names, as the arguments give it.
    Other(String),
}

impl Role {
    pub fn text(&self) -> String {
        match self {
            Role::Renderer => tr!("role-renderer"),
            Role::Extension => tr!("role-extension"),
            Role::Gpu => tr!("role-gpu"),
            Role::Zygote => tr!("role-zygote"),
            Role::CrashReporter => tr!("role-crash-reporter"),
            Role::Utility => tr!("role-utility"),
            Role::Network => tr!("role-network"),
            Role::Storage => tr!("role-storage"),
            Role::Audio => tr!("role-audio"),
            Role::VideoCapture => tr!("role-video-capture"),
            Role::Other(s) => s.clone(),
        }
    }
}

/// Flags Chromium and Electron pass their children, one of which must come with `--type` for a
/// role to show, so another program's `--type=X` names none.
const CHROMIUM_MARKERS: [&str; 11] = [
    "--field-trial-handle",
    "--crashpad-handler-pid",
    "--enable-crash-reporter",
    "--user-data-dir",
    "--service-sandbox-type",
    "--change-stack-guard-on-fork",
    "--shared-files",
    "--renderer-client-id",
    "--no-zygote-sandbox",
    "--utility-sub-type",
    "--monitor-self-annotation",
];

/// The role `argv` names; None for a browser's main process and any program that is no Chromium
/// or Electron child.
pub fn role(argv: &[&str]) -> Option<Role> {
    let args = || argv.iter().skip(1);
    let flag = |name: &str| {
        args()
            .find_map(|a| a.strip_prefix(name)?.strip_prefix('='))
            .filter(|v| !v.is_empty())
    };
    let named = |a: &str, name: &str| {
        a.strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
    };
    let ty = flag("--type")?;
    if !args().any(|a| CHROMIUM_MARKERS.iter().any(|m| named(a, m))) {
        return None;
    }
    Some(match ty {
        "renderer" if args().any(|a| *a == "--extension-process") => Role::Extension,
        "renderer" => Role::Renderer,
        "gpu-process" => Role::Gpu,
        "zygote" => Role::Zygote,
        "crashpad-handler" => Role::CrashReporter,
        "utility" => match flag("--utility-sub-type") {
            None => Role::Utility,
            Some("network.mojom.NetworkService") => Role::Network,
            Some("storage.mojom.StorageService") => Role::Storage,
            Some("audio.mojom.AudioService") => Role::Audio,
            Some("video_capture.mojom.VideoCaptureService") => Role::VideoCapture,
            Some(sub) => Role::Other(clean(sub.rsplit('.').next().unwrap_or(sub))?),
        },
        other => Role::Other(clean(other)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<&str> {
        line.split(' ').collect()
    }

    fn role_of(line: &str) -> Option<Role> {
        role(&argv(line))
    }

    #[test]
    fn chromium_children_name_their_role() {
        assert_eq!(
            role_of(
                "/opt/brave-bin/brave --type=renderer --crashpad-handler-pid=2105 \
                 --enable-crash-reporter=,stable --change-stack-guard-on-fork=enable --lang=en-US \
                 --num-raster-threads=4 --renderer-client-id=7 \
                 --shared-files=v8_context_snapshot_data:100 \
                 --field-trial-handle=3,i,9147403,1302917,262144"
            ),
            Some(Role::Renderer)
        );
        assert_eq!(
            role_of(
                "/opt/brave-bin/brave --type=renderer --crashpad-handler-pid=2105 \
                 --enable-crash-reporter=,stable --extension-process --renderer-client-id=5"
            ),
            Some(Role::Extension)
        );
        assert_eq!(
            role_of(
                "/opt/brave-bin/brave --type=gpu-process --crashpad-handler-pid=2105 \
                 --enable-crash-reporter=,stable --gpu-preferences=UAAAAAAAAAAgAAAEAAAAAAAAAAAA \
                 --shared-files --field-trial-handle=3,i,9147403,1302917,262144"
            ),
            Some(Role::Gpu)
        );
        assert_eq!(
            role_of(
                "/opt/brave-bin/brave --type=zygote --no-zygote-sandbox \
                 --crashpad-handler-pid=2105 --enable-crash-reporter=,stable"
            ),
            Some(Role::Zygote)
        );
        assert_eq!(
            role_of(
                "/opt/google/chrome/chrome --type=crashpad-handler \
                 --monitor-self-annotation=ptype=crashpad-handler --database=/tmp/c"
            ),
            Some(Role::CrashReporter)
        );
    }

    #[test]
    fn a_utility_names_its_service() {
        let utility = |sub: &str| {
            role_of(&format!(
                "/opt/brave-bin/brave --type=utility --utility-sub-type={sub} --lang=en-US \
                 --service-sandbox-type=none --crashpad-handler-pid=2105"
            ))
        };
        assert_eq!(utility("network.mojom.NetworkService"), Some(Role::Network));
        assert_eq!(utility("storage.mojom.StorageService"), Some(Role::Storage));
        assert_eq!(utility("audio.mojom.AudioService"), Some(Role::Audio));
        assert_eq!(
            utility("video_capture.mojom.VideoCaptureService"),
            Some(Role::VideoCapture)
        );
        assert_eq!(
            utility("data_decoder.mojom.DataDecoderService"),
            Some(Role::Other("DataDecoderService".into())),
            "an unknown service shows its interface's name"
        );
        assert_eq!(
            role_of("/opt/brave-bin/brave --type=utility --service-sandbox-type=utility"),
            Some(Role::Utility)
        );
    }

    #[test]
    fn electron_children_name_their_role() {
        assert_eq!(
            role_of(
                "/usr/share/code/code --type=renderer --crashpad-handler-pid=4312 \
                 --enable-crash-reporter=a0f6e1b2,no_channel --user-data-dir=/home/u/.config/Code \
                 --standard-schemes=vscode-webview,vscode-file --enable-sandbox \
                 --app-path=/usr/share/code/resources/app --lang=en-US"
            ),
            Some(Role::Renderer)
        );
        assert_eq!(
            role_of(
                "/usr/share/code/code --type=utility --utility-sub-type=node.mojom.NodeService \
                 --lang=en-US --service-sandbox-type=none --dns-result-order=ipv4first"
            ),
            Some(Role::Other("NodeService".into()))
        );
    }

    #[test]
    fn an_unknown_type_shows_as_given_cleaned_and_cut() {
        let marked = |ty: &str| role(&["chromium", ty, "--field-trial-handle=3,i,1,2,262144"]);
        assert_eq!(marked("--type=broker"), Some(Role::Other("broker".into())));
        assert_eq!(Role::Other("broker".into()).text(), "broker");
        assert_eq!(
            marked("--type=a\nb\tc"),
            Some(Role::Other("abc".into())),
            "control characters are dropped"
        );
        assert_eq!(
            marked(&format!("--type={}", "x".repeat(40))),
            Some(Role::Other("x".repeat(32)))
        );
        assert_eq!(marked("--type=\n"), None);
    }

    #[test]
    fn another_programs_type_flag_names_no_role() {
        assert_eq!(role_of("/usr/bin/rg --type=rust foo"), None);
        assert_eq!(role_of("/usr/bin/fd --type=file x"), None);
        assert_eq!(role_of("/usr/bin/prog --type=renderer"), None);
    }

    #[test]
    fn a_main_process_and_other_programs_have_no_role() {
        assert_eq!(role_of("/opt/brave-bin/brave"), None);
        assert_eq!(
            role_of(
                "/opt/brave-bin/brave --enable-features=UseOzonePlatform --ozone-platform=wayland"
            ),
            None
        );
        assert_eq!(
            role_of(
                "/opt/brave-bin/chrome_crashpad_handler --monitor-self \
                 --monitor-self-annotation=ptype=crashpad-handler --database=/tmp/c \
                 --initial-client-fd=5 --shared-client-connection"
            ),
            None,
            "the separate handler program is named for what it is"
        );
        assert_eq!(role_of("bash"), None);
        assert_eq!(role_of("/usr/bin/prog --type="), None);
    }
}

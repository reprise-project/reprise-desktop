//! A Wi-Fi adapter's link rate from NetworkManager, whose `Device.Wireless.Bitrate` follows the
//! driver's tx bitrate while the adapter is associated.

use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy};

use crate::airplane::{NM, NM_PATH};

const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Interface `iface`'s bitrate in kbit/s: 0 while it is not associated. An error when
/// NetworkManager is not running, does not know `iface` or `iface` is not a Wi-Fi device. The
/// calls never start NetworkManager, so a service an admin stopped stays stopped.
pub async fn bitrate(conn: &Connection, iface: &str) -> zbus::Result<u32> {
    let device: OwnedObjectPath = call(conn, NM_PATH, NM, "GetDeviceByIpIface", &(iface,)).await?;
    let get = (WIRELESS, "Bitrate");
    let rate: OwnedVariant = call(conn, device.as_str(), PROPERTIES, "Get", &get).await?;
    u32::try_from(rate)
}

/// NetworkManager's `method` of `interface` at `path`, without starting NetworkManager.
async fn call<B, R>(
    conn: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy = zbus::proxy::Builder::<Proxy>::new(conn)
        .destination(NM)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let call = proxy.call_with_flags(method, MethodFlags::NO_AUTO_START, body);
    // call_with_flags skips the connection's method timeout.
    crate::within(crate::METHOD_TIMEOUT, call)
        .await?
        .ok_or(zbus::Error::InvalidReply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{bus, connect, serve};

    const WLAN0: &str = "/org/freedesktop/NetworkManager/Devices/3";

    struct FakeNm;

    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl FakeNm {
        fn get_device_by_ip_iface(&self, iface: &str) -> zbus::fdo::Result<OwnedObjectPath> {
            match iface {
                "wlan0" => Ok(OwnedObjectPath::try_from(WLAN0).unwrap()),
                _ => Err(zbus::fdo::Error::Failed("No device found".into())),
            }
        }
    }

    struct FakeWireless;

    #[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
    impl FakeWireless {
        #[zbus(property)]
        fn bitrate(&self) -> u32 {
            866_700
        }
    }

    #[test]
    fn a_known_wifi_device_reads_its_bitrate_and_an_unknown_one_fails() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let nm = connect(&bus.1).await;
            serve(&nm, NM_PATH, FakeNm).await;
            serve(&nm, WLAN0, FakeWireless).await;
            nm.request_name(NM).await.unwrap();
            let conn = connect(&bus.1).await;
            assert_eq!(bitrate(&conn, "wlan0").await.unwrap(), 866_700);
            assert!(bitrate(&conn, "wlan9").await.is_err(), "unknown to it");
        });
    }

    #[test]
    fn reading_a_bitrate_never_starts_network_manager() {
        let services = tempfile::tempdir().unwrap();
        let started = services.path().join("started");
        let service = format!(
            "[D-BUS Service]\nName={NM}\nExec=/bin/sh -c 'touch {}'\n",
            started.display()
        );
        std::fs::write(services.path().join("nm.service"), service).unwrap();
        let Some(bus) = crate::testbus::bus_with_services_in(services.path()) else {
            return;
        };
        let read = zbus::block_on(async { bitrate(&connect(&bus.1).await, "wlan0").await });
        assert!(read.is_err(), "no NetworkManager, no bitrate: {read:?}");
        assert!(!started.exists(), "NetworkManager is not started");
    }
}

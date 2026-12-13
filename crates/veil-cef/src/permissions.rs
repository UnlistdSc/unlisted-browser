//! Website permission mapping. Requests are held by `state` until the UI answers
//! (`RespondPermission`, D-015); requests containing unknown permission kinds are
//! denied immediately and reported as `EngineEvent::PermissionBlocked`.

use veil_engine::Permission;

// cef_media_access_permission_types_t
const MEDIA_DEVICE_AUDIO: u32 = 1;
const MEDIA_DEVICE_VIDEO: u32 = 2;
const MEDIA_DESKTOP_AUDIO: u32 = 4;
const MEDIA_DESKTOP_VIDEO: u32 = 8;

/// Map a `cef_media_access_permission_types_t` bit set.
pub(crate) fn media_permissions(bits: u32) -> Vec<Permission> {
    let mut out = Vec::new();
    if bits & MEDIA_DEVICE_VIDEO != 0 {
        out.push(Permission::Camera);
    }
    if bits & MEDIA_DEVICE_AUDIO != 0 {
        out.push(Permission::Microphone);
    }
    if bits & (MEDIA_DESKTOP_AUDIO | MEDIA_DESKTOP_VIDEO) != 0 {
        out.push(Permission::ScreenCapture);
    }
    let known = MEDIA_DEVICE_AUDIO | MEDIA_DEVICE_VIDEO | MEDIA_DESKTOP_AUDIO | MEDIA_DESKTOP_VIDEO;
    if bits & !known != 0 {
        out.push(Permission::Other(bits & !known));
    }
    out
}

/// Map a `cef_permission_request_types_t` bit set (values from cef_types.h, CEF 158).
pub(crate) fn prompt_permissions(bits: u32) -> Vec<Permission> {
    const TABLE: &[(u32, Permission)] = &[
        (2, Permission::Camera),        // CAMERA_PAN_TILT_ZOOM
        (4, Permission::Camera),        // CAMERA_STREAM
        (8, Permission::ScreenCapture), // CAPTURED_SURFACE_CONTROL
        (16, Permission::ClipboardRead),
        (32, Permission::StorageAccess), // TOP_LEVEL_STORAGE_ACCESS
        (128, Permission::LocalFonts),
        (256, Permission::Geolocation),
        (2048, Permission::IdleDetection),
        (4096, Permission::Microphone),
        (8192, Permission::Midi),
        (16384, Permission::Downloads), // MULTIPLE_DOWNLOADS
        (32768, Permission::Notifications),
        (65536, Permission::KeyboardLock),
        (131072, Permission::PointerLock),
        (262144, Permission::ProtectedMedia),
        (1048576, Permission::StorageAccess),
        (8388608, Permission::WindowManagement),
        (16777216, Permission::FileSystemAccess),
        (33554432, Permission::LocalNetwork),
        (67108864, Permission::LocalNetwork),
        (134217728, Permission::LocalNetwork), // LOOPBACK_NETWORK
        (268435456, Permission::Sensors),
    ];
    let mut out: Vec<Permission> = Vec::new();
    let mut known = 0u32;
    for (bit, p) in TABLE {
        known |= bit;
        if bits & bit != 0 && !out.contains(p) {
            out.push(*p);
        }
    }
    if bits & !known != 0 {
        out.push(Permission::Other(bits & !known));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_bits() {
        assert_eq!(media_permissions(3), vec![Permission::Camera, Permission::Microphone]);
        assert_eq!(media_permissions(12), vec![Permission::ScreenCapture]);
        assert_eq!(media_permissions(0x40), vec![Permission::Other(0x40)]);
    }

    #[test]
    fn prompt_bits() {
        assert_eq!(prompt_permissions(256 | 32768), vec![Permission::Geolocation, Permission::Notifications]);
        // duplicates collapse; unknown bits surface as Other
        assert_eq!(prompt_permissions(2 | 4), vec![Permission::Camera]);
        assert_eq!(prompt_permissions(1), vec![Permission::Other(1)]); // AR_SESSION
    }
}

//! Inbound loopback into an AppContainer, through the Windows Filtering
//! Platform; see the crate documentation.

use super::imp::Sid;
use super::inbound_loopback_filter_key;
use std::ffi::c_void;
use std::io;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{FWP_E_ALREADY_EXISTS, FWP_E_FILTER_NOT_FOUND, HANDLE};
use windows::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterCreateEnumHandle0,
    FwpmFilterDeleteByKey0, FwpmFilterDestroyEnumHandle0, FwpmFilterEnum0, FwpmFreeMemory0,
    FwpmSubLayerAdd0, FwpmTransactionAbort0, FwpmTransactionBegin0, FwpmTransactionCommit0,
    FWPM_ACTION0, FWPM_CONDITION_ALE_PACKAGE_ID, FWPM_CONDITION_FLAGS, FWPM_DISPLAY_DATA0,
    FWPM_FILTER0, FWPM_FILTER_CONDITION0, FWPM_FILTER_ENUM_TEMPLATE0,
    FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT, FWPM_FILTER_FLAG_PERSISTENT,
    FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, FWPM_SUBLAYER0,
    FWPM_SUBLAYER_FLAG_PERSISTENT, FWP_ACTION_PERMIT, FWP_CONDITION_FLAG_IS_LOOPBACK,
    FWP_CONDITION_VALUE0, FWP_CONDITION_VALUE0_0, FWP_MATCH_EQUAL, FWP_MATCH_FLAGS_ALL_SET,
    FWP_SID, FWP_UINT32,
};
use windows::Win32::Security::SID;
use windows::Win32::System::Rpc::RPC_C_AUTHN_DEFAULT;

/// POM's sublayer, above the Windows Firewall's, so its hard permit is
/// decided before the firewall's AppContainer loopback block.
const SUBLAYER: GUID = GUID::from_u128(0x6f0c_5a2e_93d4_4c1b_8e57_2b9a_d4c3_1e08);
const SUBLAYER_WEIGHT: u16 = 0xffff;

const LAYERS: [(GUID, bool); 2] = [
    (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, false),
    (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, true),
];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(what: &str, status: u32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what}: {}",
            windows::core::Error::from_hresult(windows::core::HRESULT(status as i32))
        )))
    }
}

/// An open session with the filtering engine.
struct Engine(HANDLE);

impl Engine {
    fn open() -> io::Result<Self> {
        let mut handle = HANDLE::default();
        let status = unsafe {
            FwpmEngineOpen0(
                PCWSTR::null(),
                RPC_C_AUTHN_DEFAULT as u32,
                None,
                None,
                &mut handle,
            )
        };
        check("FwpmEngineOpen0", status)?;
        Ok(Self(handle))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { FwpmEngineClose0(self.0) };
    }
}

/// Lets processes outside reach the loopback servers of the AppContainer
/// `sid`: a persistent hard permit at the inbound accept layers, for that
/// AppContainer and loopback traffic only. Needs an administrator; adding it
/// again is a no-op.
pub fn allow_inbound_loopback(sid: &Sid) -> io::Result<()> {
    let engine = Engine::open()?;
    let sid_text = sid.to_string_sid()?;
    check("FwpmTransactionBegin0", unsafe {
        FwpmTransactionBegin0(engine.0, 0)
    })?;
    let result = (|| {
        let mut sublayer_name = wide("POM plugin sandbox");
        let sublayer = FWPM_SUBLAYER0 {
            subLayerKey: SUBLAYER,
            displayData: FWPM_DISPLAY_DATA0 {
                name: PWSTR(sublayer_name.as_mut_ptr()),
                description: PWSTR::null(),
            },
            flags: FWPM_SUBLAYER_FLAG_PERSISTENT,
            weight: SUBLAYER_WEIGHT,
            ..Default::default()
        };
        let status = unsafe { FwpmSubLayerAdd0(engine.0, &sublayer, None) };
        if status != FWP_E_ALREADY_EXISTS.0 as u32 {
            check("FwpmSubLayerAdd0", status)?;
        }
        let mut filter_name = wide(&format!(
            "POM plugin sandbox: inbound loopback for {sid_text}"
        ));
        for (layer, v6) in LAYERS {
            let mut conditions = [
                FWPM_FILTER_CONDITION0 {
                    fieldKey: FWPM_CONDITION_ALE_PACKAGE_ID,
                    matchType: FWP_MATCH_EQUAL,
                    conditionValue: FWP_CONDITION_VALUE0 {
                        r#type: FWP_SID,
                        Anonymous: FWP_CONDITION_VALUE0_0 {
                            sid: sid.as_psid().0 as *mut SID,
                        },
                    },
                },
                FWPM_FILTER_CONDITION0 {
                    fieldKey: FWPM_CONDITION_FLAGS,
                    matchType: FWP_MATCH_FLAGS_ALL_SET,
                    conditionValue: FWP_CONDITION_VALUE0 {
                        r#type: FWP_UINT32,
                        Anonymous: FWP_CONDITION_VALUE0_0 {
                            uint32: FWP_CONDITION_FLAG_IS_LOOPBACK,
                        },
                    },
                },
            ];
            let filter = FWPM_FILTER0 {
                filterKey: GUID::from_u128(inbound_loopback_filter_key(&sid_text, v6)),
                displayData: FWPM_DISPLAY_DATA0 {
                    name: PWSTR(filter_name.as_mut_ptr()),
                    description: PWSTR::null(),
                },
                flags: FWPM_FILTER_FLAG_PERSISTENT | FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT,
                layerKey: layer,
                subLayerKey: SUBLAYER,
                numFilterConditions: conditions.len() as u32,
                filterCondition: conditions.as_mut_ptr(),
                action: FWPM_ACTION0 {
                    r#type: FWP_ACTION_PERMIT,
                    ..Default::default()
                },
                ..Default::default()
            };
            let status = unsafe { FwpmFilterAdd0(engine.0, &filter, None, None) };
            if status != FWP_E_ALREADY_EXISTS.0 as u32 {
                check("FwpmFilterAdd0", status)?;
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => check("FwpmTransactionCommit0", unsafe {
            FwpmTransactionCommit0(engine.0)
        }),
        Err(error) => {
            unsafe { FwpmTransactionAbort0(engine.0) };
            Err(error)
        }
    }
}

/// Takes the permit of [`allow_inbound_loopback`] away. Needs an
/// administrator; a permit that is not there is no error.
pub fn remove_inbound_loopback(sid: &Sid) -> io::Result<()> {
    let engine = Engine::open()?;
    let sid_text = sid.to_string_sid()?;
    for (_, v6) in LAYERS {
        let key = GUID::from_u128(inbound_loopback_filter_key(&sid_text, v6));
        let status = unsafe { FwpmFilterDeleteByKey0(engine.0, &key) };
        if status != FWP_E_FILTER_NOT_FOUND.0 as u32 {
            check("FwpmFilterDeleteByKey0", status)?;
        }
    }
    Ok(())
}

/// Diagnostics (the Windows CI): every filter of the IPv4 inbound accept
/// layer whose name mentions loopback or AppContainers, one line each.
pub fn describe_loopback_filters() -> io::Result<Vec<String>> {
    let engine = Engine::open()?;
    let template = FWPM_FILTER_ENUM_TEMPLATE0 {
        layerKey: FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
        actionMask: 0xffff_ffff,
        ..Default::default()
    };
    let mut handle = HANDLE::default();
    check("FwpmFilterCreateEnumHandle0", unsafe {
        FwpmFilterCreateEnumHandle0(engine.0, Some(&template), &mut handle)
    })?;
    let mut lines = Vec::new();
    loop {
        let mut entries: *mut *mut FWPM_FILTER0 = std::ptr::null_mut();
        let mut count = 0u32;
        let status = unsafe { FwpmFilterEnum0(engine.0, handle, 256, &mut entries, &mut count) };
        if status != 0 || count == 0 {
            if !entries.is_null() {
                unsafe { FwpmFreeMemory0(&mut entries as *mut _ as *mut *mut c_void) };
            }
            break;
        }
        for index in 0..count as usize {
            let filter = unsafe { &**entries.add(index) };
            let name = unsafe { filter.displayData.name.to_string() }.unwrap_or_default();
            let lower = name.to_lowercase();
            if !(lower.contains("loopback")
                || lower.contains("appcontainer")
                || lower.contains("isolation"))
            {
                continue;
            }
            let fields: Vec<String> = (0..filter.numFilterConditions as usize)
                .map(|c| format!("{:?}", unsafe { (*filter.filterCondition.add(c)).fieldKey }))
                .collect();
            let weight = if filter.effectiveWeight.r#type.0 == 4 {
                unsafe { *filter.effectiveWeight.Anonymous.uint64 }
            } else {
                0
            };
            lines.push(format!(
                "{name} | action {:#x} flags {:#x} sublayer {:?} weight {weight:#x} conditions {fields:?}",
                filter.action.r#type.0, filter.flags.0, filter.subLayerKey
            ));
        }
        unsafe { FwpmFreeMemory0(&mut entries as *mut _ as *mut *mut c_void) };
    }
    unsafe { FwpmFilterDestroyEnumHandle0(engine.0, handle) };
    Ok(lines)
}

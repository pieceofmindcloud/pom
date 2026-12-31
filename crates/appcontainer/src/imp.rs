//! The Win32 side of the crate; see the crate documentation.

use super::{
    push_quoted, read_record, record_grant, recorded_as_applied, Access, Grant, PATHS_CAPABILITY,
};
use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, SetHandleInformation, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_SUCCESS, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    NetworkIsolationGetAppContainerConfig, NetworkIsolationSetAppContainerConfig,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW,
    SetNamedSecurityInfoW, EXPLICIT_ACCESS_W, GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS,
    SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows::Win32::Security::{
    EqualSid, FreeSid, GetAce, GetSecurityDescriptorControl, GetTokenInformation,
    InitializeSecurityDescriptor, SetKernelObjectSecurity, SetSecurityDescriptorControl,
    SetSecurityDescriptorDacl, TokenIsAppContainer, ACCESS_ALLOWED_ACE, ACE_FLAGS, ACE_HEADER, ACL,
    DACL_SECURITY_INFORMATION, INHERITED_ACE, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_CAPABILITIES, SECURITY_DESCRIPTOR, SECURITY_DESCRIPTOR_CONTROL,
    SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_PROTECTED, SID_AND_ATTRIBUTES,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ALL_ACCESS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE, WRITE_DAC,
};
use windows::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SE_GROUP_ENABLED};
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, OpenProcessToken, UpdateProcThreadAttribute,
    WaitForSingleObject, EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

/// The capabilities every plugin's AppContainer gets: `internetClient`,
/// `internetClientServer` and `privateNetworkClientServer` (the network is
/// not filtered yet, as on Linux and macOS), and POM's own for the folders
/// above the plugin's ([`open_ancestor`]).
const CAPABILITIES: &[&str] = &["S-1-15-3-1", "S-1-15-3-2", "S-1-15-3-3", PATHS_CAPABILITY];

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("{what}: {error}"))
}

fn check(what: &str, status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(failed(what, io::Error::from_raw_os_error(status.0 as i32)))
    }
}

/// Memory Windows allocated with `LocalAlloc`.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0)));
            }
        }
    }
}

/// A SID and how Windows wants it freed.
pub struct Sid {
    sid: PSID,
    /// From `ConvertStringSidToSidW` (`LocalFree`), not from the AppContainer
    /// functions (`FreeSid`).
    local: bool,
}

// The SID is plain memory nobody else frees.
unsafe impl Send for Sid {}
unsafe impl Sync for Sid {}

impl Drop for Sid {
    fn drop(&mut self) {
        unsafe {
            if self.local {
                let _ = LocalFree(Some(HLOCAL(self.sid.0)));
            } else {
                FreeSid(self.sid);
            }
        }
    }
}

impl Sid {
    fn from_string(text: &str) -> io::Result<Self> {
        let text = wide(text);
        let mut sid = PSID::default();
        unsafe { ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &mut sid) }
            .map_err(|error| failed("ConvertStringSidToSidW", error))?;
        Ok(Self { sid, local: true })
    }

    pub fn as_psid(&self) -> PSID {
        self.sid
    }

    /// `S-1-15-2-...`, for logs.
    pub fn to_string_sid(&self) -> io::Result<String> {
        let mut text = PWSTR::null();
        unsafe { ConvertSidToStringSidW(self.sid, &mut text) }
            .map_err(|error| failed("ConvertSidToStringSidW", error))?;
        let _free = Local(text.0.cast());
        unsafe { text.to_string() }.map_err(|error| failed("SID text", error))
    }
}

/// The AppContainer profile `name`, created when it does not exist yet.
pub fn profile(name: &str, display: &str) -> io::Result<Sid> {
    if boxed().is_some() { return Sid::from_string(BOX_SID); }
    let wide_name = wide(name);
    let wide_display = wide(display);
    match unsafe {
        CreateAppContainerProfile(
            PCWSTR(wide_name.as_ptr()),
            PCWSTR(wide_display.as_ptr()),
            PCWSTR(wide_display.as_ptr()),
            None,
        )
    } {
        Ok(sid) => Ok(Sid { sid, local: false }),
        Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => derive(name),
        Err(error) => Err(failed("CreateAppContainerProfile", error)),
    }
}

/// The SID of the AppContainer `name`, whether or not its profile exists.
pub fn derive(name: &str) -> io::Result<Sid> {
    if boxed().is_some() { return Sid::from_string(BOX_SID); }
    let wide_name = wide(name);
    let sid = unsafe { DeriveAppContainerSidFromAppContainerName(PCWSTR(wide_name.as_ptr())) }
        .map_err(|error| failed("DeriveAppContainerSidFromAppContainerName", error))?;
    Ok(Sid { sid, local: false })
}

/// Deletes the profile `name`; one that does not exist is no error.
pub fn delete_profile(name: &str) -> io::Result<()> {
    let wide_name = wide(name);
    match unsafe { DeleteAppContainerProfile(PCWSTR(wide_name.as_ptr())) } {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
        Err(error) => Err(failed("DeleteAppContainerProfile", error)),
    }
}

fn mask(access: Access) -> u32 {
    match access {
        Access::ReadWrite => FILE_ALL_ACCESS.0,
        Access::ReadOnly => FILE_GENERIC_READ.0 | FILE_GENERIC_EXECUTE.0,
    }
}

/// A path's DACL, and the security descriptor that holds it.
struct Dacl {
    dacl: *mut ACL,
    _descriptor: Local,
}

fn read_dacl(path: &[u16]) -> io::Result<Dacl> {
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(path.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl),
            None,
            &mut descriptor,
        )
    };
    check("GetNamedSecurityInfoW", status)?;
    Ok(Dacl {
        dacl,
        _descriptor: Local(descriptor.0),
    })
}

/// Whether the DACL already has an explicit entry allowing `sid` at least
/// `mask`, inherited as `flags` asks.
fn has_entry(dacl: *const ACL, sid: &Sid, mask: u32, flags: ACE_FLAGS) -> bool {
    if dacl.is_null() {
        return false;
    }
    let count = unsafe { (*dacl).AceCount };
    (0..count).any(|index| unsafe {
        let mut ace: *mut c_void = std::ptr::null_mut();
        if GetAce(dacl, u32::from(index), &mut ace).is_err() || ace.is_null() {
            return false;
        }
        let header = &*(ace as *const ACE_HEADER);
        if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE
            || u32::from(header.AceFlags) & INHERITED_ACE.0 != 0
            || u32::from(header.AceFlags) & flags.0 != flags.0
        {
            return false;
        }
        let allowed = &*(ace as *const ACCESS_ALLOWED_ACE);
        let ace_sid = PSID(std::ptr::addr_of!(allowed.SidStart) as *mut c_void);
        allowed.Mask & mask == mask && EqualSid(ace_sid, sid.as_psid()).is_ok()
    })
}

fn write_entry(path: &[u16], dacl: *const ACL, entry: EXPLICIT_ACCESS_W) -> io::Result<()> {
    let mut updated: *mut ACL = std::ptr::null_mut();
    let status = unsafe {
        SetEntriesInAclW(
            Some(&[entry]),
            (!dacl.is_null()).then_some(dacl),
            &mut updated,
        )
    };
    check("SetEntriesInAclW", status)?;
    let _free = Local(updated.cast());
    let status = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(path.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(updated),
            None,
        )
    };
    check("SetNamedSecurityInfoW", status)
}

fn trustee(sid: &Sid) -> TRUSTEE_W {
    TRUSTEE_W {
        pMultipleTrustee: std::ptr::null_mut(),
        MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
        TrusteeForm: TRUSTEE_IS_SID,
        TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
        ptstrName: PWSTR(sid.as_psid().0.cast()),
    }
}

fn inheritance(path: &Path) -> ACE_FLAGS {
    if path.is_dir() {
        SUB_CONTAINERS_AND_OBJECTS_INHERIT
    } else {
        NO_INHERITANCE
    }
}

/// Whether `path` already has an explicit entry giving `sid` `access`.
pub fn has_grant(path: &Path, sid: &Sid, access: Access) -> io::Result<bool> {
    let current = read_dacl(&wide(path))?;
    Ok(has_entry(
        current.dacl,
        sid,
        mask(access),
        inheritance(path),
    ))
}

/// Gives `sid` `access` to `path` and, for a folder, everything below it:
/// Windows walks the whole tree, which takes a while on a large folder the
/// first time. Always writes, so a walk cut halfway is finished.
pub fn grant(path: &Path, sid: &Sid, access: Access) -> io::Result<()> {
    let name = wide(path);
    let current = read_dacl(&name)?;
    write_entry(
        &name,
        current.dacl,
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: mask(access),
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: inheritance(path),
            Trustee: trustee(sid),
        },
    )
}

/// Takes back every entry `path` has for `sid`.
pub fn revoke(path: &Path, sid: &Sid) -> io::Result<()> {
    let name = wide(path);
    let current = read_dacl(&name)?;
    write_entry(
        &name,
        current.dacl,
        EXPLICIT_ACCESS_W {
            grfAccessPermissions: 0,
            grfAccessMode: REVOKE_ACCESS,
            grfInheritance: NO_INHERITANCE,
            Trustee: trustee(sid),
        },
    )
}

/// What [`open_ancestor`] gives: the folder's attributes, nothing else.
fn attributes() -> u32 {
    std::env::var("MASK").ok().and_then(|v| u32::from_str_radix(&v, 16).ok()).unwrap_or(FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0)
}

/// Whether the plugins' AppContainers already may ask what `path` is.
pub fn ancestor_open(path: &Path) -> io::Result<bool> {
    let capability = Sid::from_string(PATHS_CAPABILITY)?;
    let current = read_dacl(&wide(path))?;
    Ok(has_entry(
        current.dacl,
        &capability,
        attributes(),
        NO_INHERITANCE,
    ))
}

/// Lets every plugin's AppContainer ask what the folder `path` is
/// ([`PATHS_CAPABILITY`]): this folder's attributes alone, inherited by
/// nothing. Needs the right to change the folder's ACL (an administrator for
/// the drive and `C:\Users`).
///
/// Written on the open folder with `SetKernelObjectSecurity`:
/// `SetNamedSecurityInfoW` would walk everything below, here the whole drive.
pub fn open_ancestor(path: &Path) -> io::Result<()> {
    let capability = Sid::from_string(PATHS_CAPABILITY)?;
    let name = wide(path);
    let current = read_dacl(&name)?;
    if current.dacl.is_null() || has_entry(current.dacl, &capability, attributes(), NO_INHERITANCE) {
        // No DACL at all lets everyone in.
        return Ok(());
    }
    let mut control = 0u16;
    let mut revision = 0u32;
    unsafe {
        GetSecurityDescriptorControl(
            PSECURITY_DESCRIPTOR(current._descriptor.0),
            &mut control,
            &mut revision,
        )
    }
    .map_err(|error| failed("GetSecurityDescriptorControl", error))?;

    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: attributes(),
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: trustee(&capability),
    };
    let mut updated: *mut ACL = std::ptr::null_mut();
    let status = unsafe { SetEntriesInAclW(Some(&[entry]), Some(current.dacl), &mut updated) };
    check("SetEntriesInAclW", status)?;
    let _free = Local(updated.cast());

    // The entries keep their order and their inherited marks; the folder goes
    // on inheriting (or not) from the one above it as before.
    let keep = SE_DACL_AUTO_INHERITED | SE_DACL_PROTECTED;
    let mut bits = SECURITY_DESCRIPTOR_CONTROL(control) & keep;
    if bits.contains(SE_DACL_AUTO_INHERITED) {
        bits |= SE_DACL_AUTO_INHERIT_REQ;
    }
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let descriptor = PSECURITY_DESCRIPTOR(std::ptr::from_mut(&mut descriptor).cast());
    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
    unsafe {
        InitializeSecurityDescriptor(descriptor, SECURITY_DESCRIPTOR_REVISION)
            .and_then(|()| SetSecurityDescriptorDacl(descriptor, true, Some(updated), false))
            .and_then(|()| {
                SetSecurityDescriptorControl(descriptor, keep | SE_DACL_AUTO_INHERIT_REQ, bits)
            })
    }
    .map_err(|error| failed("build the folder's security descriptor", error))?;

    let folder = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            READ_CONTROL.0 | WRITE_DAC.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|error| failed("open the folder", error))?;
    let written = unsafe { SetKernelObjectSecurity(folder, DACL_SECURITY_INFORMATION, descriptor) };
    unsafe {
        let _ = CloseHandle(folder);
    }
    written.map_err(|error| failed("SetKernelObjectSecurity", error))
}

/// Applies every grant the record does not list as finished, recording each
/// before it starts (so an uninstall takes it back even if it is cut) and
/// marking it finished after. A grant the record lists as finished and the
/// ACL still has costs one read. A path that does not exist is skipped (as
/// Landlock skips it); a grant Windows refuses (a folder whose ACL the user
/// may not change) comes back as a warning, and the plugin goes on without
/// it, as it would on Linux without the folder.
pub fn grant_all(sid: &Sid, grants: &[Grant], record: &Path) -> io::Result<Vec<String>> {
    let listed = read_record(record)?;
    let mut warnings = Vec::new();
    for grant in grants {
        let path = Path::new(&grant.path);
        if !path.exists() {
            continue;
        }
        if recorded_as_applied(&listed, grant) && has_grant(path, sid, grant.access)? {
            continue;
        }
        record_grant(record, grant, false)?;
        match self::grant(path, sid, grant.access) {
            Ok(()) => record_grant(record, grant, true)?,
            Err(error) => warnings.push(format!("{}: {error}", grant.path)),
        }
    }
    Ok(warnings)
}

/// Takes back every grant the record lists, deletes the record and the
/// profile. Grants that could not be taken back are named in the error.
pub fn remove(name: &str, record: &Path) -> io::Result<()> {
    let sid = derive(name)?;
    let mut failures = Vec::new();
    for grant in read_record(record)? {
        let path = Path::new(&grant.path);
        if path.exists() {
            if let Err(error) = revoke(path, &sid) {
                failures.push(format!("{}: {error}", grant.path));
            }
        }
    }
    if failures.is_empty() {
        match std::fs::remove_file(record) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                failures.push(format!("{}: {error}", record.display()))
            }
            _ => {}
        }
    }
    if let Err(error) = delete_profile(name) {
        failures.push(error.to_string());
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(failures.join("; ")))
    }
}

/// The SIDs Windows lets reach loopback servers outside their AppContainer.
/// The list stays allocated: Windows documents no way to free it, and the
/// node reads it once per plugin start.
fn loopback_list() -> io::Result<&'static [SID_AND_ATTRIBUTES]> {
    let mut count = 0u32;
    let mut list: *mut SID_AND_ATTRIBUTES = std::ptr::null_mut();
    let status = unsafe { NetworkIsolationGetAppContainerConfig(&mut count, &mut list) };
    check("NetworkIsolationGetAppContainerConfig", WIN32_ERROR(status))?;
    if list.is_null() || count == 0 {
        return Ok(&[]);
    }
    Ok(unsafe { std::slice::from_raw_parts(list, count as usize) })
}

/// Whether the AppContainer `sid` may reach loopback servers outside it.
pub fn loopback_exempt(sid: &Sid) -> io::Result<bool> {
    Ok(loopback_list()?
        .iter()
        .any(|entry| unsafe { EqualSid(entry.Sid, sid.as_psid()) }.is_ok()))
}

/// Lists `sid` as exempt from the loopback block. Needs an administrator:
/// `ERROR_ACCESS_DENIED` otherwise.
pub fn add_loopback_exemption(sid: &Sid) -> io::Result<()> {
    let listed = loopback_list()?;
    if listed
        .iter()
        .any(|entry| unsafe { EqualSid(entry.Sid, sid.as_psid()) }.is_ok())
    {
        return Ok(());
    }
    let mut entries = listed.to_vec();
    entries.push(SID_AND_ATTRIBUTES {
        Sid: sid.as_psid(),
        Attributes: 0,
    });
    let status = unsafe { NetworkIsolationSetAppContainerConfig(&entries) };
    check("NetworkIsolationSetAppContainerConfig", WIN32_ERROR(status))
}

/// Whether this process runs inside an AppContainer.
pub fn in_app_container() -> io::Result<bool> {
    if std::env::var_os("POM_BOXED").is_some() { return Ok(true); }
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|error| failed("OpenProcessToken", error))?;
    let mut value = 0u32;
    let mut length = 0u32;
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenIsAppContainer,
            Some(std::ptr::addr_of_mut!(value).cast()),
            std::mem::size_of::<u32>() as u32,
            &mut length,
        )
    };
    unsafe {
        let _ = CloseHandle(token);
    }
    result.map_err(|error| failed("GetTokenInformation", error))?;
    Ok(value != 0)
}

/// A process started by [`spawn`].
pub struct Process(HANDLE);

unsafe impl Send for Process {}

impl Process {
    /// Waits for it to end and gives its exit code.
    pub fn wait(&self) -> io::Result<u32> {
        unsafe { WaitForSingleObject(self.0, INFINITE) };
        let mut code = 1u32;
        unsafe { GetExitCodeProcess(self.0, &mut code) }
            .map_err(|error| failed("GetExitCodeProcess", error))?;
        Ok(code)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// An attribute list, deleted when dropped; the buffer is kept aligned.
struct AttributeList {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    _buffer: Vec<usize>,
}

impl AttributeList {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0usize;
        // The first call only measures, and fails by design.
        let _ = unsafe { InitializeProcThreadAttributeList(None, count, None, &mut size) };
        let mut buffer = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &mut size) }
            .map_err(|error| failed("InitializeProcThreadAttributeList", error))?;
        Ok(Self {
            list,
            _buffer: buffer,
        })
    }

    fn set<T>(&self, attribute: u32, value: *const T, size: usize) -> io::Result<()> {
        unsafe {
            UpdateProcThreadAttribute(
                self.list,
                0,
                attribute as usize,
                Some(value.cast()),
                size,
                None,
                None,
            )
        }
        .map_err(|error| failed("UpdateProcThreadAttribute", error))
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

fn std_handle(which: STD_HANDLE) -> Option<HANDLE> {
    unsafe { GetStdHandle(which) }
        .ok()
        .filter(|handle| !handle.is_invalid() && !handle.0.is_null())
}

/// Starts `program` with `args` inside the AppContainer `sid`, in `cwd`,
/// with this process's environment. It inherits this process's standard
/// input, output and error and no other handle.
pub fn spawn(
    sid: &Sid,
    program: &Path,
    args: &[OsString],
    cwd: Option<&Path>,
) -> io::Result<Process> {
    if let Some(kind) = boxed() { return spawn_boxed(&kind, sid, program, args, cwd); }
    let capabilities = CAPABILITIES
        .iter()
        .map(|text| Sid::from_string(text))
        .collect::<io::Result<Vec<_>>>()?;
    let mut entries: Vec<SID_AND_ATTRIBUTES> = capabilities
        .iter()
        .map(|capability| SID_AND_ATTRIBUTES {
            Sid: capability.as_psid(),
            Attributes: SE_GROUP_ENABLED as u32,
        })
        .collect();
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: sid.as_psid(),
        Capabilities: entries.as_mut_ptr(),
        CapabilityCount: entries.len() as u32,
        Reserved: 0,
    };

    let standard = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(std_handle);
    let mut inherited: Vec<HANDLE> = Vec::new();
    for handle in standard.iter().flatten() {
        if !inherited.contains(handle) {
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
                .map_err(|error| failed("SetHandleInformation", error))?;
            inherited.push(*handle);
        }
    }

    let attributes = AttributeList::new(if inherited.is_empty() { 1 } else { 2 })?;
    attributes.set(
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
        &security,
        std::mem::size_of::<SECURITY_CAPABILITIES>(),
    )?;
    if !inherited.is_empty() {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            inherited.as_ptr(),
            inherited.len() * std::mem::size_of::<HANDLE>(),
        )?;
    }

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    if !inherited.is_empty() {
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = standard[0].unwrap_or_default();
        startup.StartupInfo.hStdOutput = standard[1].unwrap_or_default();
        startup.StartupInfo.hStdError = standard[2].unwrap_or_default();
    }
    startup.lpAttributeList = attributes.list;

    let mut line = Vec::new();
    push_quoted(
        &mut line,
        &program.as_os_str().encode_wide().collect::<Vec<_>>(),
    );
    for arg in args {
        push_quoted(&mut line, &arg.encode_wide().collect::<Vec<_>>());
    }
    line.push(0);
    let program = wide(program);
    let cwd = cwd.map(wide);
    let mut process = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR(program.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            !inherited.is_empty(),
            EXTENDED_STARTUPINFO_PRESENT,
            None,
            cwd.as_ref()
                .map_or(PCWSTR::null(), |cwd| PCWSTR(cwd.as_ptr())),
            &startup.StartupInfo,
            &mut process,
        )
    }
    .map_err(|error| failed("CreateProcessW", error))?;
    unsafe {
        let _ = CloseHandle(process.hThread);
    }
    drop(capabilities);
    Ok(Process(process.hProcess))
}

const BOX_SID: &str = "S-1-5-21-1111111111-2222222222-3333333333-4444";
fn boxed() -> Option<String> { std::env::var("BOX").ok().filter(|b| !b.is_empty()) }

fn allow_object(handle: HANDLE, sid: &Sid, mask: u32) -> io::Result<()> {
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SetSecurityInfo, SE_WINDOW_OBJECT};
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    check("GetSecurityInfo", unsafe { GetSecurityInfo(handle, SE_WINDOW_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut dacl), None, Some(&mut sd)) })?;
    let _sd = Local(sd.0);
    let entry = EXPLICIT_ACCESS_W { grfAccessPermissions: mask, grfAccessMode: GRANT_ACCESS, grfInheritance: NO_INHERITANCE, Trustee: trustee(sid) };
    let mut new: *mut ACL = std::ptr::null_mut();
    check("SetEntriesInAclW", unsafe { SetEntriesInAclW(Some(&[entry]), Some(dacl), &mut new) })?;
    let _new = Local(new.cast());
    check("SetSecurityInfo", unsafe { SetSecurityInfo(handle, SE_WINDOW_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None) })
}

fn spawn_boxed(kind: &str, sid: &Sid, program: &Path, args: &[OsString], cwd: Option<&Path>) -> io::Result<Process> {
    use windows::Win32::Security::{CreateRestrictedToken, SetTokenInformation, TokenDefaultDacl, DISABLE_MAX_PRIVILEGE, LUA_TOKEN, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DEFAULT_DACL, TOKEN_DUPLICATE};
    use windows::Win32::System::StationsAndDesktops::{CreateDesktopW, GetProcessWindowStation, DESKTOP_CONTROL_FLAGS};
    use windows::Win32::System::Threading::CreateProcessAsUserW;
    std::env::set_var("POM_BOXED", "1");
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT, &mut token) }.map_err(|e| failed("OpenProcessToken", e))?;
    let mut names = vec!["S-1-1-0", "S-1-5-12"];
    names.push(if kind == "aap" { "S-1-15-2-1" } else { "S-1-5-32-545" });
    let sids = names.iter().map(|n| Sid::from_string(n)).collect::<io::Result<Vec<_>>>()?;
    let mut only: Vec<SID_AND_ATTRIBUTES> = sids.iter().map(|s| SID_AND_ATTRIBUTES { Sid: s.as_psid(), Attributes: 0 }).collect();
    only.push(SID_AND_ATTRIBUTES { Sid: sid.as_psid(), Attributes: 0 });
    let mut inside = HANDLE::default();
    unsafe { CreateRestrictedToken(token, DISABLE_MAX_PRIVILEGE | LUA_TOKEN, None, None, Some(&only), &mut inside) }.map_err(|e| failed("CreateRestrictedToken", e))?;
    let mut size = 0u32;
    let _ = unsafe { GetTokenInformation(inside, TokenDefaultDacl, None, 0, &mut size) };
    let mut buffer = vec![0usize; (size as usize).div_ceil(8)];
    unsafe { GetTokenInformation(inside, TokenDefaultDacl, Some(buffer.as_mut_ptr().cast()), size, &mut size) }.map_err(|e| failed("GetTokenInformation", e))?;
    let old = unsafe { (*(buffer.as_ptr() as *const TOKEN_DEFAULT_DACL)).DefaultDacl };
    let entry = EXPLICIT_ACCESS_W { grfAccessPermissions: 0x1000_0000, grfAccessMode: GRANT_ACCESS, grfInheritance: NO_INHERITANCE, Trustee: trustee(sid) };
    let mut new: *mut ACL = std::ptr::null_mut();
    check("SetEntriesInAclW", unsafe { SetEntriesInAclW(Some(&[entry]), Some(old), &mut new) })?;
    let default = TOKEN_DEFAULT_DACL { DefaultDacl: new };
    unsafe { SetTokenInformation(inside, TokenDefaultDacl, std::ptr::from_ref(&default).cast(), std::mem::size_of::<TOKEN_DEFAULT_DACL>() as u32) }.map_err(|e| failed("SetTokenInformation", e))?;

    let station = unsafe { GetProcessWindowStation() }.map_err(|e| failed("GetProcessWindowStation", e))?;
    if let Err(e) = allow_object(HANDLE(station.0), sid, 0x000F_037F) { eprintln!("box: window station: {e}"); }
    let mut desktop_name = wide("pom-plugin-box");
    match unsafe { CreateDesktopW(PCWSTR(desktop_name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x1000_0000, None) } {
        Ok(desktop) => if let Err(e) = allow_object(HANDLE(desktop.0), sid, 0x000F_01FF) { eprintln!("box: desktop: {e}"); },
        Err(e) => { eprintln!("box: CreateDesktopW: {e}"); desktop_name = wide(""); }
    }

    let standard = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(std_handle);
    let mut inherited: Vec<HANDLE> = Vec::new();
    for handle in standard.iter().flatten() {
        if !inherited.contains(handle) {
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }.map_err(|e| failed("SetHandleInformation", e))?;
            inherited.push(*handle);
        }
    }
    let attributes = AttributeList::new(1)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited.as_ptr(), inherited.len() * std::mem::size_of::<HANDLE>())?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = standard[0].unwrap_or_default();
    startup.StartupInfo.hStdOutput = standard[1].unwrap_or_default();
    startup.StartupInfo.hStdError = standard[2].unwrap_or_default();
    startup.StartupInfo.lpDesktop = PWSTR(desktop_name.as_mut_ptr());
    startup.lpAttributeList = attributes.list;
    let mut line = Vec::new();
    push_quoted(&mut line, &program.as_os_str().encode_wide().collect::<Vec<_>>());
    for arg in args { push_quoted(&mut line, &arg.encode_wide().collect::<Vec<_>>()); }
    line.push(0);
    let program = wide(program);
    let cwd = cwd.map(wide);
    let mut process = PROCESS_INFORMATION::default();
    unsafe { CreateProcessAsUserW(Some(inside), PCWSTR(program.as_ptr()), Some(PWSTR(line.as_mut_ptr())), None, None, true, EXTENDED_STARTUPINFO_PRESENT, None, cwd.as_ref().map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())), &startup.StartupInfo, &mut process) }.map_err(|e| failed("CreateProcessAsUserW", e))?;
    unsafe { let _ = CloseHandle(process.hThread); }
    Ok(Process(process.hProcess))
}

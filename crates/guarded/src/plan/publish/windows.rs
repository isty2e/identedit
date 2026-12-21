use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::ptr::null_mut;

use tempfile::{Builder, NamedTempFile};
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE,
    GetVolumeInformationByHandleW,
};
use windows_sys::Win32::System::SystemServices::FILE_PERSISTENT_ACLS;

pub(super) fn check_output(output: &Path) -> io::Result<()> {
    // Joining a name to a canonical parent switches to verbatim path semantics.
    // Don't create a different file from the one the caller will open, or a stream.
    if output.file_name() != std::path::absolute(output)?.file_name()
        || output
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().contains(&b':'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an ordinary plan file name",
        ));
    }
    Ok(())
}

pub(super) fn create(builder: &Builder, parent: &Path) -> io::Result<NamedTempFile> {
    // Protected DACL: no inherited grants, full access for the owner only.
    let mut descriptor = null_mut();
    // SAFETY: the SDDL is NUL-terminated and the out pointer is valid.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::core::w!("D:P(A;;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let staged = builder.make_in(parent, |path| {
        let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: name and the security descriptor live through CreateFileW.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                // NamedTempFile may unlink before closing the handle on a write error.
                FILE_SHARE_DELETE,
                &security,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the new file handle is owned and transferred exactly once.
        Ok(unsafe { File::from_raw_handle(handle) })
    });
    // SAFETY: the conversion allocated this descriptor with LocalAlloc.
    unsafe { LocalFree(descriptor) };
    let staged = staged?;

    let mut flags = 0;
    // SAFETY: the handle remains open; only the flags output is requested.
    if unsafe {
        GetVolumeInformationByHandleW(
            staged.as_file().as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Plan output requires a volume with persistent ACLs",
        ));
    }
    Ok(staged)
}

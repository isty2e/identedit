use std::ffi::{CString, c_char, c_int, c_void};
use std::fs::File;
use std::io;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{from_ref, null_mut};

// Darwin's sys/acl.h and sys/fcntl.h. A directory ACL can grant access
// independently of mode 0600, so disable inheritance at creation, not later.
const ACL_FLAG_NO_INHERIT: c_int = 1 << 17;
const FILESEC_MODE: c_int = 4;
const FILESEC_ACL: c_int = 5;

unsafe extern "C" {
    fn acl_init(count: c_int) -> *mut c_void;
    fn acl_get_flagset_np(acl: *mut c_void, flags: *mut *mut c_void) -> c_int;
    fn acl_add_flag_np(flags: *mut c_void, flag: c_int) -> c_int;
    fn acl_free(acl: *mut c_void) -> c_int;
    fn filesec_init() -> *mut c_void;
    fn filesec_set_property(sec: *mut c_void, property: c_int, value: *const c_void) -> c_int;
    fn filesec_free(sec: *mut c_void);
    fn openx_np(path: *const c_char, flags: c_int, sec: *mut c_void) -> c_int;
}

pub(super) fn create(path: &Path) -> io::Result<File> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    let mode: libc::mode_t = 0o600;
    let open = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    let mut flags = null_mut();

    // SAFETY: both allocations are checked before use and released after openx_np.
    // The flag set borrows the ACL. FILESEC_MODE and FILESEC_ACL take pointers to
    // mode_t and acl_t respectively. The path is NUL-terminated and lives through open.
    unsafe {
        let sec = filesec_init();
        if sec.is_null() {
            return Err(io::Error::last_os_error());
        }
        let acl = acl_init(0);
        let result = if acl.is_null()
            || acl_get_flagset_np(acl, &mut flags) != 0
            || acl_add_flag_np(flags, ACL_FLAG_NO_INHERIT) != 0
            || filesec_set_property(sec, FILESEC_MODE, from_ref(&mode).cast()) != 0
            || filesec_set_property(sec, FILESEC_ACL, from_ref(&acl).cast()) != 0
        {
            Err(io::Error::last_os_error())
        } else {
            let fd = openx_np(name.as_ptr(), open, sec);
            if fd < 0 {
                Err(io::Error::last_os_error())
            } else {
                // Transfer ownership of the newly opened descriptor exactly once.
                Ok(File::from_raw_fd(fd))
            }
        };
        filesec_free(sec);
        if !acl.is_null() {
            acl_free(acl);
        }
        result
    }
}

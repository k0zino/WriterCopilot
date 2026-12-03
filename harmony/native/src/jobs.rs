use anyhow::{Context, ensure};
use napi_ohos::{
    Env, Error, Result, Task,
    bindgen_prelude::{AsyncTask, ToNapiValue, TypeName},
};
use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint},
    fs::File,
    io::Read,
    os::{fd::FromRawFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
    ptr,
};

pub fn into_js<T>(result: anyhow::Result<T>) -> Result<T> {
    result.map_err(|err| Error::from_reason(format!("{err:#}")))
}

type Work<T> = Box<dyn FnOnce() -> anyhow::Result<T> + Send>;

pub struct Job<T>(Option<Work<T>>);

impl<T: Send + 'static + ToNapiValue + TypeName> Task for Job<T> {
    type Output = T;
    type JsValue = T;

    fn compute(&mut self) -> Result<T> {
        let work = self
            .0
            .take()
            .ok_or_else(|| Error::from_reason("任务已结束。"))?;
        into_js(work())
    }

    fn resolve(&mut self, _: Env, value: T) -> Result<T> {
        Ok(value)
    }
}

pub fn background<T: Send + 'static + ToNapiValue + TypeName>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> AsyncTask<Job<T>> {
    AsyncTask::new(Job(Some(Box::new(work))))
}

/// Duplicate a system picker descriptor before queuing a task, so the worker
/// owns it and cannot accidentally close or access a reused descriptor.
pub fn duplicate(fd: i32) -> anyhow::Result<File> {
    // SAFETY: fcntl validates the descriptor; this operation takes one integer.
    let own = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    ensure!(own >= 0, "无法读取所选文件。");
    // SAFETY: own is valid and newly owned after successful fcntl.
    Ok(unsafe { File::from_raw_fd(own) })
}

pub fn read_text(file: File, limit: usize) -> anyhow::Result<String> {
    ensure!(file.metadata()?.is_file(), "请选择常规文件。");
    let mut text = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut text)
        .context("只能读取 UTF-8 文本文件。")?;
    ensure!(
        text.len() <= limit && !text.contains('\0'),
        "文件过大或包含 NUL。"
    );
    Ok(text)
}

unsafe extern "C" {
    fn OH_FileUri_GetPathFromUri(uri: *const c_char, len: c_uint, path: *mut *mut c_char) -> c_int;
}

pub fn local_path(uri: &str) -> anyhow::Result<PathBuf> {
    let uri = CString::new(uri).context("文件位置无效。")?;
    let len = c_uint::try_from(uri.as_bytes().len()).context("文件位置过长。")?;
    let mut out = ptr::null_mut();
    // SAFETY: supply a NUL-terminated URI and storage for the output pointer.
    let code = unsafe { OH_FileUri_GetPathFromUri(uri.as_ptr(), len, &mut out) };
    ensure!(
        code == 0 && !out.is_null(),
        "无法访问所选位置。请选择本机目录。"
    );
    // SAFETY: on success the SDK returns a NUL-terminated, malloc-owned path.
    let path = unsafe {
        let owned =
            Path::new(std::ffi::OsStr::from_bytes(CStr::from_ptr(out).to_bytes())).to_owned();
        libc::free(out.cast());
        owned
    };
    ensure!(path.is_absolute(), "所选位置不是本机路径。");
    Ok(path)
}

#[expect(
    clippy::module_inception,
    reason = "保留现有的 native::native 公开路径"
)]
pub mod native;
pub(crate) mod native_access;
pub mod native_access_controller;
pub mod native_array;
#[cfg(unix)]
pub(crate) mod native_channel;
pub mod native_class;
pub mod native_io;
mod native_management;
pub mod native_math;
mod native_nio;
pub mod native_object;
mod native_reflect;
mod native_socket;
pub mod native_system;
pub(crate) mod native_thread;
pub mod native_throwable;
pub(crate) mod native_unsafe;
pub(crate) mod native_zip;
pub(crate) mod native_zipfile;

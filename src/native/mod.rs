#[expect(
    clippy::module_inception,
    reason = "保留现有的 native::native 公开路径"
)]
pub mod native;
pub(crate) mod native_access;
#[path = "java/security/access_controller.rs"]
pub mod native_access_controller;
#[path = "java/lang/array.rs"]
pub mod native_array;
#[cfg(unix)]
#[path = "sun/nio/channel.rs"]
pub(crate) mod native_channel;
#[path = "java/lang/class.rs"]
pub mod native_class;
#[path = "java/io/io.rs"]
pub mod native_io;
#[path = "sun/management/management.rs"]
mod native_management;
#[path = "java/lang/math.rs"]
pub mod native_math;
#[path = "sun/nio/nio.rs"]
mod native_nio;
#[path = "java/lang/object.rs"]
pub mod native_object;
#[path = "java/lang/reflect.rs"]
mod native_reflect;
#[path = "java/net/socket.rs"]
mod native_socket;
#[path = "java/lang/system.rs"]
pub mod native_system;
#[path = "java/lang/thread.rs"]
pub(crate) mod native_thread;
#[path = "java/lang/throwable.rs"]
pub mod native_throwable;
#[path = "sun/misc/unsafe.rs"]
pub(crate) mod native_unsafe;
#[path = "java/util/zip.rs"]
pub(crate) mod native_zip;
#[path = "java/util/zipfile.rs"]
pub(crate) mod native_zipfile;

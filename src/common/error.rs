mod exception;
mod io;
mod vm_error;

pub use exception::Exception;
pub use io::IOErrorKind;
pub use vm_error::{ClassChangeType, JvmError};

/// JVM 可抛出异常/错误的统一枚举
///
/// 这是 Java 异常处理机制的 Rust 实现，严格按照 JVM 规范分类：
/// - Exception: 程序可处理的异常（分为运行时异常和检查异常）
/// - Error: 严重系统错误，应用程序不应捕获
#[derive(Debug, Clone, PartialEq)]
pub enum Throwable {
    /// 程序异常（可恢复）
    Exception(Exception),
    /// 系统错误（不可恢复）
    Error(JvmError),
    /// Heap identity of an already constructed Java throwable.
    JavaObject(u32),
}

impl Throwable {
    /// 获取错误信息
    pub fn message(&self) -> String {
        match self {
            Throwable::Exception(e) => e.message(),
            Throwable::Error(e) => e.message(),
            Throwable::JavaObject(id) => format!("Java throwable #{}", id),
        }
    }

    /// 判断是否为运行时异常
    pub fn is_runtime_exception(&self) -> bool {
        match self {
            Throwable::Exception(e) => e.is_runtime_exception(),
            _ => false,
        }
    }

    /// 判断是否为检查异常
    pub fn is_checked_exception(&self) -> bool {
        match self {
            Throwable::Exception(e) => e.is_checked_exception(),
            _ => false,
        }
    }

    /// 判断是否为错误（Error）
    pub fn is_error(&self) -> bool {
        matches!(self, Throwable::Error(_))
    }

    /// 判断是否为虚拟机错误
    pub fn is_virtual_machine_error(&self) -> bool {
        match self {
            Throwable::Error(e) => e.is_virtual_machine_error(),
            _ => false,
        }
    }

    /// 判断是否为链接错误
    pub fn is_linkage_error(&self) -> bool {
        match self {
            Throwable::Error(e) => e.is_linkage_error(),
            _ => false,
        }
    }

    /// 获取异常/错误的简短名称
    pub fn type_name(&self) -> &'static str {
        match self {
            Throwable::Exception(e) => e.type_name(),
            Throwable::Error(e) => e.type_name(),
            Throwable::JavaObject(_) => "Throwable",
        }
    }
}

// ========== Display 实现 ==========

impl std::fmt::Display for Throwable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Throwable::Exception(e) => write!(f, "Exception in thread: {}", e.message()),
            Throwable::Error(e) => write!(f, "Error: {}", e.message()),
            Throwable::JavaObject(_) => f.write_str(&self.message()),
        }
    }
}

impl std::fmt::Display for Exception {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.type_name(), self.message())
    }
}

impl std::fmt::Display for JvmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.type_name(), self.message())
    }
}

impl std::error::Error for Throwable {}
impl std::error::Error for Exception {}
impl std::error::Error for JvmError {}

// ========== From 实现（便于转换）===========

impl From<Exception> for Throwable {
    fn from(e: Exception) -> Self {
        Throwable::Exception(e)
    }
}

impl From<JvmError> for Throwable {
    fn from(e: JvmError) -> Self {
        Throwable::Error(e)
    }
}

#[cfg(test)]
mod tests;

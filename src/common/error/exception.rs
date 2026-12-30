use super::IOErrorKind;

/// 程序异常类型
///
/// 对应 Java 的 Exception 类及其子类，严格按照 JVM 规范分为：
/// - RuntimeException: 运行时异常，无需在方法签名中声明
/// - CheckedException: 检查异常，必须在方法签名中声明
#[derive(Debug, Clone, PartialEq)]
pub enum Exception {
    // ========== RuntimeException（运行时异常）==========
    // 这些异常继承自 java.lang.RuntimeException
    /// 空指针异常
    /// 当应用程序试图在需要对象的地方使用 null 时抛出
    NullPointerException(String),

    /// 数组索引越界异常
    /// 使用非法索引访问数组时抛出（索引为负或大于等于数组大小）
    ArrayIndexOutOfBoundsException {
        index: i32,
        length: i32,
        message: String,
    },

    /// 数组存储类型不兼容
    ArrayStoreException(String),

    /// 类转换异常
    /// 试图将对象强制转换为不是实例的子类时抛出
    ClassCastException {
        from_type: String,
        to_type: String,
        message: String,
    },

    /// 算术异常
    /// 出现异常的算术条件时抛出（如整数除以零）
    ArithmeticException(String),

    /// 非法参数异常
    /// 向方法传递非法或不合适的参数时抛出
    IllegalArgumentException(String),

    /// 非法状态异常
    /// 在非法或不适当的时间调用方法时抛出
    IllegalStateException(String),
    IllegalMonitorStateException(String),

    /// 索引越界异常
    /// 指示某种索引（如数组、字符串或向量）越界时抛出
    IndexOutOfBoundsException(String),

    /// 负数组大小异常
    /// 当应用程序试图创建大小为负的数组时抛出
    NegativeArraySizeException(String),

    /// 数字格式异常
    /// 当应用程序试图将字符串转换为数值类型，但字符串格式不匹配时抛出
    NumberFormatException(String),

    /// 并发修改异常
    /// 当检测到对象不允许并发修改时抛出
    ConcurrentModificationException(String),

    /// 不支持的操作异常
    /// 当不支持请求的操作时抛出
    UnsupportedOperationException(String),

    // ========== CheckedException（检查异常）==========
    // 这些异常继承自 java.lang.Exception 但不是 RuntimeException
    CloneNotSupportedException(String),
    SyncFailedException(String),
    UnknownHostException(String),

    /// IO异常
    /// 发生某种 I/O 异常时抛出的信号
    IOException {
        kind: IOErrorKind,
        message: String,
        path: Option<String>,
    },

    /// 类未找到异常
    /// 当应用程序试图通过字符串名加载类但找不到类定义时抛出
    ClassNotFoundException {
        class_name: String,
        cause: Option<String>,
        message: String,
    },

    /// 文件未找到异常
    /// 试图打开指定路径名表示的文件失败时抛出
    FileNotFoundException {
        path: String,
        message: String,
    },

    /// 中断异常
    /// 当线程在等待、睡眠或其他方式占用时被中断时抛出
    InterruptedException(String),

    /// 安全异常
    /// 由安全管理器抛出的异常，指示违反安全规定
    SecurityException(String),

    /// 超时异常
    /// 阻塞操作超时时抛出
    SocketTimeoutException(String),
    ConnectException(String),
    TimeoutException(String),

    /// 解析异常
    /// 解析字符串或数据时发生错误
    DataFormatException(String),
    ParseException {
        target: String,
        position: usize,
        message: String,
    },

    /// SQL 异常
    /// 提供关于数据库访问错误或其他错误的信息
    SQLException {
        sql_state: Option<String>,
        error_code: Option<i32>,
        message: String,
    },

    /// 反射操作异常
    /// 反射操作的基础异常
    ReflectiveOperationException(String),
    InstantiationException(String),
}

impl Exception {
    /// 获取异常信息
    pub fn message(&self) -> String {
        match self {
            Exception::NullPointerException(msg)
            | Exception::CloneNotSupportedException(msg)
            | Exception::ArithmeticException(msg)
            | Exception::DataFormatException(msg)
            | Exception::IllegalArgumentException(msg)
            | Exception::IllegalStateException(msg)
            | Exception::IllegalMonitorStateException(msg)
            | Exception::IndexOutOfBoundsException(msg)
            | Exception::ArrayStoreException(msg)
            | Exception::NegativeArraySizeException(msg)
            | Exception::NumberFormatException(msg)
            | Exception::ConcurrentModificationException(msg)
            | Exception::UnsupportedOperationException(msg)
            | Exception::InterruptedException(msg)
            | Exception::SecurityException(msg)
            | Exception::UnknownHostException(msg)
            | Exception::SyncFailedException(msg)
            | Exception::SocketTimeoutException(msg)
            | Exception::ConnectException(msg)
            | Exception::TimeoutException(msg)
            | Exception::InstantiationException(msg)
            | Exception::ReflectiveOperationException(msg) => msg.clone(),

            Exception::ArrayIndexOutOfBoundsException {
                index,
                length,
                message,
            } => {
                format!("{} (index={}, length={})", message, index, length)
            }

            Exception::ClassCastException {
                from_type,
                to_type,
                message,
            } => {
                format!("{} (from={}, to={})", message, from_type, to_type)
            }

            Exception::IOException {
                kind,
                message,
                path,
            } => {
                if let Some(p) = path {
                    format!("{}: {} at '{}'", kind, message, p)
                } else {
                    format!("{}: {}", kind, message)
                }
            }

            Exception::ClassNotFoundException {
                class_name,
                cause,
                message,
            } => {
                if let Some(c) = cause {
                    format!("{} (class={}, cause={})", message, class_name, c)
                } else if message == class_name {
                    message.clone()
                } else {
                    format!("{} (class={})", message, class_name)
                }
            }

            Exception::FileNotFoundException { path, message } => {
                format!("{}: '{}'", message, path)
            }

            Exception::ParseException {
                target,
                position,
                message,
            } => {
                format!("{} at position {} in '{}'", message, position, target)
            }

            Exception::SQLException {
                sql_state,
                error_code,
                message,
            } => {
                let mut details = Vec::new();
                if let Some(code) = error_code {
                    details.push(format!("error code: {}", code));
                }
                if let Some(state) = sql_state {
                    details.push(format!("SQL state: {}", state));
                }
                if details.is_empty() {
                    message.clone()
                } else {
                    format!("{} ({})", message, details.join(", "))
                }
            }
        }
    }

    /// 获取异常类型名称
    pub fn type_name(&self) -> &'static str {
        match self {
            Exception::NullPointerException(_) => "NullPointerException",
            Exception::CloneNotSupportedException(_) => "CloneNotSupportedException",
            Exception::ArrayIndexOutOfBoundsException { .. } => "ArrayIndexOutOfBoundsException",
            Exception::ClassCastException { .. } => "ClassCastException",
            Exception::ArithmeticException(_) => "ArithmeticException",
            Exception::IllegalArgumentException(_) => "IllegalArgumentException",
            Exception::IllegalStateException(_) => "IllegalStateException",
            Exception::IllegalMonitorStateException(_) => "IllegalMonitorStateException",
            Exception::IndexOutOfBoundsException(_) => "IndexOutOfBoundsException",
            Exception::ArrayStoreException(_) => "ArrayStoreException",
            Exception::NegativeArraySizeException(_) => "NegativeArraySizeException",
            Exception::NumberFormatException(_) => "NumberFormatException",
            Exception::ConcurrentModificationException(_) => "ConcurrentModificationException",
            Exception::UnsupportedOperationException(_) => "UnsupportedOperationException",
            Exception::IOException { .. } => "IOException",
            Exception::UnknownHostException(_) => "UnknownHostException",
            Exception::SyncFailedException(_) => "SyncFailedException",
            Exception::ClassNotFoundException { .. } => "ClassNotFoundException",
            Exception::FileNotFoundException { .. } => "FileNotFoundException",
            Exception::InterruptedException(_) => "InterruptedException",
            Exception::SecurityException(_) => "SecurityException",
            Exception::SocketTimeoutException(_) => "SocketTimeoutException",
            Exception::ConnectException(_) => "ConnectException",
            Exception::TimeoutException(_) => "TimeoutException",
            Exception::DataFormatException(_) => "DataFormatException",
            Exception::ParseException { .. } => "ParseException",
            Exception::SQLException { .. } => "SQLException",
            Exception::InstantiationException(_) => "InstantiationException",
            Exception::ReflectiveOperationException(_) => "ReflectiveOperationException",
        }
    }

    /// 判断是否为运行时异常
    pub fn is_runtime_exception(&self) -> bool {
        matches!(
            self,
            Exception::NullPointerException(_)
                | Exception::ArrayIndexOutOfBoundsException { .. }
                | Exception::ClassCastException { .. }
                | Exception::ArithmeticException(_)
                | Exception::IllegalArgumentException(_)
                | Exception::IllegalStateException(_)
                | Exception::IllegalMonitorStateException(_)
                | Exception::IndexOutOfBoundsException(_)
                | Exception::ArrayStoreException(_)
                | Exception::NegativeArraySizeException(_)
                | Exception::NumberFormatException(_)
                | Exception::ConcurrentModificationException(_)
                | Exception::UnsupportedOperationException(_)
        )
    }

    /// 判断是否为检查异常
    pub fn is_checked_exception(&self) -> bool {
        !self.is_runtime_exception()
    }
}

impl Exception {
    /// 创建空指针异常
    pub fn null_pointer(msg: impl Into<String>) -> Self {
        Exception::NullPointerException(msg.into())
    }

    /// 创建数组索引越界异常
    pub fn array_index_out_of_bounds(index: i32, length: i32, msg: impl Into<String>) -> Self {
        Exception::ArrayIndexOutOfBoundsException {
            index,
            length,
            message: msg.into(),
        }
    }

    /// 创建类转换异常
    pub fn class_cast(
        from: impl Into<String>,
        to: impl Into<String>,
        msg: impl Into<String>,
    ) -> Self {
        Exception::ClassCastException {
            from_type: from.into(),
            to_type: to.into(),
            message: msg.into(),
        }
    }

    /// 创建类未找到异常
    pub fn class_not_found(class_name: impl Into<String>, msg: impl Into<String>) -> Self {
        Exception::ClassNotFoundException {
            class_name: class_name.into(),
            cause: None,
            message: msg.into(),
        }
    }

    /// 创建 IO 异常
    pub fn io_error(kind: IOErrorKind, msg: impl Into<String>, path: Option<String>) -> Self {
        Exception::IOException {
            kind,
            message: msg.into(),
            path,
        }
    }
}

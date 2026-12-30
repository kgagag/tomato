/// IO错误类型分类
#[derive(Debug, Clone, PartialEq)]
pub enum IOErrorKind {
    NotFound,
    PermissionDenied,
    ConnectionRefused,
    ConnectionReset,
    ConnectionAborted,
    NotConnected,
    AddrInUse,
    AddrNotAvailable,
    BrokenPipe,
    AlreadyExists,
    WouldBlock,
    InvalidInput,
    InvalidData,
    TimedOut,
    WriteZero,
    Interrupted,
    UnexpectedEof,
    Unsupported,
    Other,
}

impl std::fmt::Display for IOErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IOErrorKind::NotFound => write!(f, "File not found"),
            IOErrorKind::PermissionDenied => write!(f, "Permission denied"),
            IOErrorKind::ConnectionRefused => write!(f, "Connection refused"),
            IOErrorKind::ConnectionReset => write!(f, "Connection reset"),
            IOErrorKind::ConnectionAborted => write!(f, "Connection aborted"),
            IOErrorKind::NotConnected => write!(f, "Not connected"),
            IOErrorKind::AddrInUse => write!(f, "Address already in use"),
            IOErrorKind::AddrNotAvailable => write!(f, "Address not available"),
            IOErrorKind::BrokenPipe => write!(f, "Broken pipe"),
            IOErrorKind::AlreadyExists => write!(f, "File already exists"),
            IOErrorKind::WouldBlock => write!(f, "Operation would block"),
            IOErrorKind::InvalidInput => write!(f, "Invalid input"),
            IOErrorKind::InvalidData => write!(f, "Invalid data"),
            IOErrorKind::TimedOut => write!(f, "Operation timed out"),
            IOErrorKind::WriteZero => write!(f, "Write zero bytes"),
            IOErrorKind::Interrupted => write!(f, "Operation interrupted"),
            IOErrorKind::UnexpectedEof => write!(f, "Unexpected end of file"),
            IOErrorKind::Unsupported => write!(f, "Unsupported operation"),
            IOErrorKind::Other => write!(f, "Other I/O error"),
        }
    }
}

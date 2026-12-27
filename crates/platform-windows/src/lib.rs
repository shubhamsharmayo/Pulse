#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::WindowsPlatform;

#[cfg(not(windows))]
mod stub;

#[cfg(not(windows))]
pub use stub::WindowsPlatform;

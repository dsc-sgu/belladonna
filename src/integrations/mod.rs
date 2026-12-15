//! Преобразование внешних данных и команд в формат приложения и обратно.

#[cfg(feature = "anytype")]
pub(crate) mod anytype;
pub(crate) mod bank;
pub(crate) mod fns;
pub(crate) mod json;

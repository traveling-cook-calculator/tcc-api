//! E-mail delivery: the outbox is filled inside the request transactions (see
//! `EmailOutboxRepository`), this module sends what is queued.
//!
//! * `context`: turns a queued row into the context of its template (links,
//!   language, route stops), at send time.
//! * `templates`: the small template engine and the template files.
//! * `strings`: translated text modules.
//! * `theme`: colours and heading font taken from the active schedule design.
//! * `worker`: claims due rows, renders, sends via SMTP, records the result.

pub mod context;
mod strings;
pub mod templates;
pub mod theme;
pub mod worker;

# accesskit_macos 0.26.3, with a fix

A copy of the published crate (MIT or Apache-2.0, https://github.com/AccessKit/accesskit), used instead of it through
`[patch.crates-io]`.

It gives the view of a window another class, and the original puts the old one back when the window closes. On a Mac with a Touch
Bar, the system observes the view by then, which changes its class as well. The observer could then no longer be removed, and the
program was stopped: "Cannot remove an observer". `src/subclass.rs` is the one of version 0.27.3, which leaves the class alone in that
case. GPUI 0.3 needs 0.26.

Remove this folder once GPUI uses 0.27.3 or later.

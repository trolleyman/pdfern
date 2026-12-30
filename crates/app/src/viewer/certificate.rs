//! Signing with a certificate, and saying what the certificate signatures of a document are worth.
use super::markup::{Spot, Tool, lines};
use super::signature::Signature;
use super::*;
use crate::field::FieldEvent;
use pdfrond_pdf::NewSignature;
use pdfrond_sign::{Error, Identity, Verdict, check};

/// Signing, from the choice of a certificate to the place on the page.
pub(super) enum Certifying {
    Choosing { file: Option<(String, Arc<Vec<u8>>)>, wrong: bool, saved: Vec<Signature>, look: Option<usize> },
    Placing { identity: Arc<Identity>, look: Option<Signature>, from: Option<(usize, Spot)> },
}

/// What a certificate signature of the document is worth, in words.
pub(super) struct Signed {
    /// The signature itself, by which it is found again.
    contents: Vec<u8>,
    pub(super) text: String,
}

pub(super) const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// `D:20261228120000Z` as people write it.
pub(super) fn written_date(time: &str) -> Option<String> {
    let digits = time.strip_prefix("D:").unwrap_or(time);
    let part = |r: std::ops::Range<usize>| digits.get(r)?.parse::<usize>().ok();
    Some(format!("{} {} {}", part(6..8)?, MONTHS.get(part(4..6)?.checked_sub(1)?)?, part(0..4)?))
}

/// Seconds since 1970 as a year, month, day, hour, minute and second.
pub(super) fn calendar(seconds: u64) -> [u64; 6] {
    let (days, rest) = (seconds / 86400, seconds % 86400);
    // Counted from March of the year 0, so that leap days come last.
    let days = days + 719_468;
    let era = days / 146_097;
    let day = days % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (d, m) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    [year + era * 400 + (m <= 2) as u64, m, d, rest / 3600, rest / 60 % 60, rest % 60]
}

pub(super) fn now() -> u64 {
    #[cfg(target_family = "wasm")]
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
    #[cfg(not(target_family = "wasm"))]
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs())
}

/// What to say about each signature. Takes a moment, for large files.
pub(super) fn describe(document: &Document) -> Vec<Signed> {
    let about = |s: &pdfrond_pdf::Signature| {
        let checked = if s.is_sound { check(&s.contents, &document.signed_parts(s)) } else { None };
        // Someone could sign nothing at all, and seem to have signed everything.
        let Some(checked) = checked else { return "A signature could not be checked.".to_string() };
        // In quotes, since anyone can make a certificate with any name, even one that looks like a verdict.
        let (name, issuer) = (format!("\"{}\"", checked.name), format!("\"{}\"", checked.issuer));
        let date = written_date(&s.time).map(|d| format!(" on {d}")).unwrap_or_default();
        let state = match checked.verdict {
            Verdict::Intact if s.is_followed => "The file was changed afterwards.",
            Verdict::Intact => "Unchanged since.",
            Verdict::Changed => return format!("Invalid signature by {name}: the document was changed."),
            Verdict::Forged => return format!("Invalid signature by {name}."),
            Verdict::Unknown => return format!("Signature by {name} could not be checked."),
        };
        let trust = if checked.self_signed {
            "Self-signed certificate, identity not verified.".to_string()
        } else {
            format!("Certificate from {issuer}, not verified.")
        };
        format!("Signed by {name}{date}. {state} {trust}")
    };
    document.signatures().into_iter().map(|s| Signed { text: about(&s), contents: s.contents }).collect()
}

/// The message about all signatures, or about the first ones if there are many.
pub(super) fn summary(signed: &[Signed]) -> Option<String> {
    const SHOWN: usize = 3;
    let mut lines: Vec<String> = signed.iter().take(SHOWN).map(|s| s.text.clone()).collect();
    if signed.len() > SHOWN {
        lines.push(format!("{} more signatures", signed.len() - SHOWN));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

impl Viewer {
    pub(super) fn sign_with_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.pick(None, cx);
        self.certifying = Some(Certifying::Choosing { file: None, wrong: false, saved: Signature::saved(), look: None });
        self.certificate_field.update(cx, |f, cx| f.set_text("", cx));
        // So that Escape closes it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn choose_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Certificates, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match (chosen, &mut this.certifying) {
                (Ok(Some(chosen)), Some(Certifying::Choosing { file, wrong, .. })) => {
                    (*file, *wrong) = (Some((chosen.name, chosen.data.into())), false);
                    this.certificate_field.update(cx, |f, cx| {
                        f.set_text("", cx);
                        f.take_focus(window, cx);
                    });
                    cx.notify();
                }
                (Err(e), _) => this.say(e, cx),
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn choose_look(&mut self, new: Option<usize>, cx: &mut Context<Self>) {
        if let Some(Certifying::Choosing { look, .. }) = &mut self.certifying {
            *look = new;
            cx.notify();
        }
    }

    pub(super) fn certificate_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Enter { .. } => self.open_certificate(window, cx),
            FieldEvent::Escape => self.stop_certifying(window, cx),
            _ => {}
        }
    }

    fn open_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Certifying::Choosing { file: Some((_, data)), wrong, saved, look }) = &mut self.certifying else { return };
        let look = look.and_then(|i| saved.get(i).cloned());
        let password = self.certificate_field.read(cx).text().to_string();
        match Identity::open(data, &password) {
            Ok(identity) => {
                let time = now();
                if !(identity.valid.0..=identity.valid.1).contains(&time) {
                    self.stop_certifying(window, cx);
                    return self.say(format!("The certificate of {} {}", identity.name, if time > identity.valid.1 { "has expired" } else { "is not valid yet" }), cx);
                }
                self.pick(None, cx);
                self.markup.open = true;
                self.markup.set_tool(Tool::Certify);
                self.certifying = Some(Certifying::Placing { identity: Arc::new(identity), look, from: None });
                self.focus.focus(window, cx);
                let name = match &self.certifying {
                    Some(Certifying::Placing { identity, .. }) => identity.name.clone(),
                    _ => String::new(),
                };
                self.say(format!("Click where the signature of {name} goes, or drag a box"), cx);
            }
            Err(Error::Password) => *wrong = true,
            Err(e) => {
                self.stop_certifying(window, cx);
                self.say(format!("Could not use this certificate: {e}."), cx);
            }
        }
        // It is not needed any more.
        if !matches!(self.certifying, Some(Certifying::Choosing { .. })) {
            self.certificate_field.update(cx, |f, cx| f.set_text("", cx));
        }
        cx.notify();
    }

    pub(super) fn stop_certifying(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.certifying = None;
        self.certificate_field.update(cx, |f, cx| f.set_text("", cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn is_certifying(&self) -> bool {
        self.markup.tool() == Some(Tool::Certify)
    }

    pub(super) fn certify_down(&mut self, page: usize, at: Spot, cx: &mut Context<Self>) {
        if let Some(Certifying::Placing { from, .. }) = &mut self.certifying {
            *from = Some((page, at));
            self.drag = Some(Drag::Markup);
            cx.notify();
        }
    }

    /// The box that is being dragged, on its page.
    fn certified_place(&self) -> Option<(usize, [f32; 4])> {
        let Some(Certifying::Placing { from: Some((page, from)), .. }) = &self.certifying else { return None };
        let (to, (w, h)) = (self.mouse_on(*page), self.sizes[*page]);
        let to = (to.0.clamp(0.0, w), to.1.clamp(0.0, h));
        Some((*page, [from.0.min(to.0), from.1.min(to.1), from.0.max(to.0), from.1.max(to.1)]))
    }

    pub(super) fn certify_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.certified_place();
        let Some(Certifying::Placing { identity, look, from }) = &mut self.certifying else { return };
        *from = None;
        let (Some((page, mut rect)), identity, look) = (place, identity.clone(), look.clone()) else { return };
        if (rect[2] - rect[0]) * self.zoom < 20.0 {
            // Only a click: a box of the usual size, on the page.
            let (w, h) = self.sizes[page];
            let (wide, high) = (if look.is_some() { 250.0_f32 } else { 180.0 }.min(w), 44.0_f32.min(h));
            let (x, y) = (rect[0].min(w - wide), rect[1].min(h - high));
            rect = [x, y, x + wide, y + high];
        }
        rect[1] = rect[1].min(self.sizes[page].1 - 12.0);
        rect[3] = rect[3].max(rect[1] + 12.0);
        self.pick(None, cx);
        self.certifying = None;
        self.message = None;
        let Some(document) = self.document.clone() else { return };
        let signed_version = document.clone();
        let time = now();
        let [y, m, d, hour, minute, second] = calendar(time);
        let stamp = format!("D:{y:04}{m:02}{d:02}{hour:02}{minute:02}{second:02}Z");
        let words = vec![format!("Signed by {}", identity.name), written_date(&stamp).unwrap_or_default()];
        let folder = self.path.as_deref().and_then(platform::folder);
        let stem = std::path::Path::new(&self.name.to_string()).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let file = self.versions.file();
        let work = cx.background_executor().spawn(async move {
            let sign = |parts: &[&[u8]]| {
                let signature = identity.sign(parts).map_err(|e| e.to_string())?;
                // Better not signed than signed wrongly.
                match check(&signature, parts) {
                    Some(checked) if checked.verdict == Verdict::Intact => Ok(signature),
                    _ => Err("the certificate and its private key do not match".into()),
                }
            };
            let make = |mark: Option<pdfrond_pdf::SignatureMark>| {
                document.sign(&NewSignature { page, rect, name: &identity.name, lines: &words, mark, time: &stamp }, sign)
            };
            let data = match &look {
                Some(look) => look.with_mark(make),
                None => make(None),
            }
            .map_err(|e| e.0)?;
            // Once to save, and once to show.
            let open = |data| document.reopen(data).map_err(|e| e.0);
            Ok::<_, String>((open(data.clone())?, open(data)?))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (saved, shown) = match work.await {
                Ok(both) => both,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(format!("Could not sign: {e}."), cx))),
            };
            let Ok(place) = this.update(cx, |_, cx| platform::save(format!("{stem} signed.pdf"), folder, None, Arc::new(saved), cx)) else { return };
            let place = place.await;
            let signed = cx.background_executor().spawn(async move { (describe(&shown), shown.bookmarks(), shown) }).await;
            let _ = this.update_in(cx, |this, window, cx| match place {
                Ok(Some(place)) if Arc::ptr_eq(&file, &this.versions.file()) => {
                    let (signed, bookmarks, document) = signed;
                    let file = Chosen { name: place.name, path: place.path, data: vec![], stamp: place.stamp };
                    let opened = edit::Opened { file, document, bookmarks, picture: false, signed };
                    let after = edit::After::Show(Box::new(opened));
                    // Changes made in the meantime are not in the signed file.
                    let same = this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &signed_version));
                    if same { this.go_on(after, window, cx) } else { this.unless_modified(after, window, cx) }
                }
                Ok(_) => {}
                Err(e) => this.say(e, cx),
            });
        })
        .detach();
    }

    /// A press on a signature says what it is worth. Whether there is one.
    pub(super) fn signature_down(&mut self, page: usize, at: Spot, cx: &mut Context<Self>) -> bool {
        let Some(document) = self.document.as_ref().filter(|_| !self.signed.is_empty()) else { return false };
        // Where it is now, as pages can have moved.
        let here = |s: &pdfrond_pdf::Signature| {
            s.place.is_some_and(|(on, r)| on == page && at.0 >= r[0] && at.0 <= r[2] && at.1 >= r[1] && at.1 <= r[3])
        };
        let Some(signature) = document.signatures().into_iter().find(here) else { return false };
        let Some(text) = self.signed.iter().find(|s| s.contents == signature.contents).map(|s| s.text.clone()) else { return false };
        let text = if self.is_modified(cx) { format!("The document has unsaved changes. {text}") } else { text };
        self.say(text, cx);
        true
    }

    /// Checks again what signatures say, after the file was saved.
    pub(super) fn check_again(&mut self, saved: Arc<Document>, cx: &mut Context<Self>) {
        if self.signed.is_empty() {
            return;
        }
        let file = self.versions.file();
        let breaks = saved.breaks_signatures();
        let relocked = saved.changes_password();
        let work = cx.background_executor().spawn(async move { saved.reopen(saved.save()).map(|d| describe(&d)).unwrap_or_default() });
        cx.spawn(async move |this, cx| {
            let signed = work.await;
            let _ = this.update(cx, |this, cx| {
                if Arc::ptr_eq(&file, &this.versions.file()) {
                    let same = signed.iter().map(|s| &s.text).eq(this.signed.iter().map(|s| &s.text));
                    this.signed = signed;
                    if relocked && !same {
                        this.say("Changing the password invalidated the signature.", cx);
                    } else if breaks {
                        this.say("Repairing the damaged file invalidated its signature.", cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn draw_certifying(&self, page: usize, t: Theme) -> Option<AnyElement> {
        let (_, r) = self.certified_place().filter(|(on, _)| *on == page)?;
        let [l, top, r, b] = r.map(|v| v * self.zoom);
        Some(lines(move |at| vec![[(l, top), (r, top), (r, b), (l, b), (l, top)].map(at).to_vec()], 1.5, t.accent))
    }

    pub(super) fn is_choosing_certificate(&self) -> bool {
        matches!(self.certifying, Some(Certifying::Choosing { .. }))
    }

    pub(super) fn certificate_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let Some(Certifying::Choosing { file, wrong, saved, look }) = &self.certifying else { return None };
        let label = |text: &'static str| div().text_color(t.faint).child(text);
        let name = file.as_ref().map(|f| SharedString::from(f.0.clone()));
        let choose = text_button("certificate-file", if name.is_some() { "Change..." } else { "Choose file..." }, name.is_none(), t)
            .on_click(cx.listener(|this, _, window, cx| this.choose_certificate(window, cx)));
        let panel = Self::panel(t)
            .w(px(460.0))
            .child(Self::panel_title("Sign with certificate"))
            .child(label("Shows who signed the file, and whether it was changed since."))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(choose)
                    .child(div().flex_1().min_w_0().truncate().when(name.is_none(), |d| d.text_color(t.faint)).child(name.unwrap_or("A .p12 or .pfx file".into()))),
            )
            .when(file.is_some(), |d| {
                d.child(label(if *wrong { "Wrong password" } else { "Certificate password" }))
                    .child(password::password_box("certificate-password", &self.certificate_field, None, t, cx))
                    .child(label("Appearance"))
                    .child(Self::signature_choices(saved, *look, t, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        text_button("certificate-cancel", "Cancel", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.stop_certifying(window, cx))),
                    )
                    .when(file.is_some(), |d| {
                        d.child(
                            text_button("certificate-open", "Next", true, t)
                                .on_click(cx.listener(|this, _, window, cx| this.open_certificate(window, cx))),
                        )
                    }),
            );
        Some(Self::over_pages().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::{calendar, written_date};

    #[test]
    fn dates_are_right() {
        assert_eq!(calendar(0), [1970, 1, 1, 0, 0, 0]);
        assert_eq!(calendar(951_782_399), [2000, 2, 28, 23, 59, 59]);
        assert_eq!(calendar(951_782_400), [2000, 2, 29, 0, 0, 0]);
        assert_eq!(calendar(1_798_459_200), [2026, 12, 28, 12, 0, 0]);
        assert_eq!(written_date("D:20261228120000+01'00'").as_deref(), Some("28 December 2026"));
        assert_eq!(written_date("soon"), None);
    }
}

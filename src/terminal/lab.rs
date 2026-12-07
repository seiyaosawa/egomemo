use super::text::Console;
use super::TerminalOptions;
use crate::native::{add, ns, set_frame, string, view, Id, Owned, Rect};
use objc::declare::ClassDecl;
use objc::runtime::{Class, Object, Sel};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use std::time::Instant;

const DURATION_MS: u128 = 13_400;
const RUN_REQUEST: &str = "egomemoLabRunRequest";
const JOBS: [Job; 4] = [
    Job {
        tag: "DEPS",
        color: 32,
        command: "pnpm install --reporter=append-only",
        start: 0,
        end: 10_200,
    },
    Job {
        tag: "BUILD",
        color: 36,
        command: "pnpm exec tsc --noEmit && pnpm exec vite build",
        start: 180,
        end: 11_200,
    },
    Job {
        tag: "HASH",
        color: 35,
        command: "verify-cache --verbose",
        start: 350,
        end: 12_100,
    },
    Job {
        tag: "TEST",
        color: 33,
        command: "pnpm exec vitest run --reporter=verbose",
        start: 540,
        end: 13_400,
    },
];
const PACKAGES: &[&str] = &[
    "@workspace/core",
    "@workspace/renderer",
    "typescript",
    "vite",
    "nanoid",
    "rollup",
    "esbuild",
    "zod",
    "undici",
    "semver",
    "debug",
];
const FEATURES: &[&str] = &[
    "editor",
    "clipboard",
    "layout",
    "markdown",
    "theme",
    "explorer",
    "document",
    "settings",
    "session",
];

struct Job {
    tag: &'static str,
    color: u8,
    command: &'static str,
    start: u128,
    end: u128,
}

impl Job {
    fn progress(&self, elapsed: u128) -> u128 {
        (elapsed.saturating_sub(self.start) * 100 / (self.end - self.start)).min(100)
    }

    fn event(&self, serial: usize, progress: u128) -> String {
        let path = FEATURES[serial * 5 % FEATURES.len()];
        let number = serial * 17 + 1;
        let checksum = (number as u32 ^ 0x5bf03635).wrapping_mul(0x045d9f3b);
        match self.tag {
            "DEPS" => {
                let package = PACKAGES[number % PACKAGES.len()];
                format!(
                    "fetching {package}@{}.{}  [{progress}% verified]",
                    1 + number % 8,
                    number % 39
                )
            }
            "BUILD" => format!("compiling src/{path}/mod.rs  [{progress}%]"),
            "HASH" => format!("verified object {checksum:08x}  [{progress}%]"),
            _ => format!("✓ {path} fixture {serial:04} passed"),
        }
    }
}

pub struct TerminalLab {
    root: Owned,
    consoles: [Console; 5],
    command: Owned,
    label: Owned,
    button: Owned,
    target: Owned,
    requested: Box<Cell<bool>>,
    started: Option<Instant>,
    last_render: Option<u128>,
    dimensions: (f64, f64),
}

impl TerminalLab {
    /// Creates an in-memory animation with five consoles and no shell.
    pub unsafe fn new(light: bool) -> Self {
        let root = view(class!(NSView), Rect::new(0.0, 0.0, 960.0, 650.0));
        let _: () = msg_send![*root, setAccessibilityLabel: ns("Terminal Lab")];
        let options = TerminalOptions {
            font: "",
            size: 12.0,
            scrollback: 100,
            cursor: "bar",
            light,
        };
        let consoles = std::array::from_fn(|_| Console::new(&options));
        for (index, console) in consoles.iter().enumerate() {
            let title = format!("Terminal {}", index + 1);
            let _: () = msg_send![console.text_view, setAccessibilityLabel: ns(&title)];
            add(*root, *console.scroll_view);
        }
        let label = crate::native::label(
            "~/workspace  git:(main)  $",
            Rect::new(0.0, 0.0, 170.0, 24.0),
        );
        let command = view(class!(NSTextField), Rect::new(0.0, 0.0, 345.0, 24.0));
        let _: () = msg_send![*command, setAccessibilityLabel: ns("Terminal Lab command")];
        let _: () = msg_send![*command, setPlaceholderString: ns("pnpm -r run prepare:workspace")];
        let requested = Box::new(Cell::new(false));
        let target = Owned::take(msg_send![target_class(), new]);
        (*(*target)).set_ivar(
            RUN_REQUEST,
            (&*requested as *const Cell<bool>)
                .cast::<c_void>()
                .cast_mut(),
        );
        let button = crate::native::button(
            *target,
            "Run simulation ⌃↩",
            0,
            Rect::new(0.0, 0.0, 175.0, 24.0),
        );
        let _: () = msg_send![*button, setKeyEquivalent: ns("\r")];
        let _: () = msg_send![*button, setKeyEquivalentModifierMask: 1_usize << 18];
        add(*root, *label);
        add(*root, *command);
        add(*root, *button);
        Self {
            root,
            consoles,
            command,
            label,
            button,
            target,
            requested,
            started: None,
            last_render: None,
            dimensions: (0.0, 0.0),
        }
    }

    pub fn view(&self) -> Id {
        *self.root
    }

    pub fn responder(&self) -> Id {
        *self.command
    }

    pub unsafe fn update(&mut self) {
        let window: Id = msg_send![*self.root, window];
        if window.is_null() {
            self.dimensions = (0.0, 0.0);
            return;
        }
        let frame: Rect = msg_send![*self.root, bounds];
        let (width, height) = (frame.size.width, frame.size.height);
        if width < 50.0 || height < 70.0 {
            return;
        }
        let resized = self.dimensions != (width, height);
        if resized {
            self.dimensions = (width, height);
            let margin = 8.0;
            let gap = 3.0;
            let column = (width - 2.0 * margin - gap) / 2.0;
            let coordinator_height = ((height - 34.0) * 0.43).max(8.0);
            let row = ((height - 34.0 - coordinator_height - 3.0 * gap) / 2.0).max(8.0);
            set_frame(
                *self.label,
                Rect::new(margin, height - 30.0, 170.0, 24.0),
                0,
            );
            set_frame(
                *self.command,
                Rect::new(181.0, height - 30.0, (width - 372.0).max(24.0), 24.0),
                0,
            );
            set_frame(
                *self.button,
                Rect::new((width - 184.0).max(208.0), height - 30.0, 175.0, 24.0),
                0,
            );
            for index in 0..4 {
                let y = coordinator_height + 2.0 * gap + (1 - index / 2) as f64 * (row + gap);
                let x = margin + (index % 2) as f64 * (column + gap);
                set_frame(
                    *self.consoles[index].scroll_view,
                    Rect::new(x, y, column, row),
                    0,
                );
            }
            set_frame(
                *self.consoles[4].scroll_view,
                Rect::new(margin, gap, width - 2.0 * margin, coordinator_height),
                0,
            );
        }
        if self.requested.replace(false) {
            self.started = Some(Instant::now());
            self.last_render = None;
        }
        let elapsed = self
            .started
            .map(|start| start.elapsed().as_millis().min(DURATION_MS));
        if !resized && elapsed.map(|time| time / 100) == self.last_render {
            return;
        }
        self.last_render = elapsed.map(|time| time / 100);
        let command: Id = msg_send![*self.command, stringValue];
        let command = string(command);
        let command = if command.trim().is_empty() {
            "pnpm -r run prepare:workspace"
        } else {
            command.trim()
        };
        for (index, console) in self.consoles.iter().enumerate() {
            let Some((rows, cols)) = console.size() else {
                continue;
            };
            let mut parser = vt100::Parser::new(rows, cols, 0);
            let script = match elapsed {
                None if index == 4 => "\x1b[?25lSESSION  tty05\r\nEnter a command and press Control + Return to run the simulation.\r\nNo shell, network, or workspace writes.".into(),
                None => format!("\x1b[?25lTerminal {}  tty0{}\r\n~/workspace  git:(main)  $", index + 1, index + 1),
                Some(time) if index == 4 => coordinator(time, command, usize::from(cols)),
                Some(time) => worker(&JOBS[index], time, usize::from(rows)),
            };
            parser.process(script.as_bytes());
            console.render(parser.screen(), false);
        }
    }
}

impl Drop for TerminalLab {
    fn drop(&mut self) {
        unsafe { (*(*self.target)).set_ivar(RUN_REQUEST, ptr::null_mut::<c_void>()) }
    }
}

fn worker(job: &Job, elapsed: u128, rows: usize) -> String {
    let progress = job.progress(elapsed);
    let serial = (elapsed.saturating_sub(job.start).min(job.end - job.start) / 83) as usize;
    let visible = rows.saturating_sub(3).min(serial);
    let mut text = format!(
        "\x1b[?25l\x1b[{}m[{}]\x1b[m $ {}\r\n",
        job.color, job.tag, job.command
    );
    for item in serial.saturating_sub(visible)..serial {
        text.push_str(&job.event(item, progress));
        text.push_str("\r\n");
    }
    if progress == 100 {
        text.push_str("Process exited with code 0");
    }
    text
}

fn coordinator(elapsed: u128, command: &str, cols: usize) -> String {
    // Text entered in the simulation is displayed only. Control bytes are removed before VT parsing.
    let command: String = command
        .chars()
        .filter(|character| !character.is_control())
        .take(160)
        .collect();
    let mut text = format!("\x1b[?25lSESSION  tty05  $ {command}\r\n");
    for job in JOBS {
        let progress = job.progress(elapsed);
        let size = cols.saturating_sub(18).clamp(5, 56);
        let filled = (progress as usize * size) / 100;
        let bar = format!("{}{}", "█".repeat(filled), "░".repeat(size - filled));
        text.push_str(&format!(
            "\x1b[{}m[{}]\x1b[m {bar} {progress:3}%\r\n",
            job.color, job.tag
        ));
    }
    if elapsed < DURATION_MS {
        let serial = (elapsed / 720) as usize;
        let package = PACKAGES[serial % PACKAGES.len()];
        let percent = (elapsed % 720) * 100 / 720;
        text.push_str(&format!(
            "[fetch]  {package}@{}.{}  {percent:3}%\r\n[verify] package batch {serial:04}",
            1 + serial % 8,
            serial % 12
        ));
    } else {
        text.push_str("\x1b[32mSUCCESS\x1b[m  [DONE] 4 workers exited with code 0\r\nNetwork: 0 B. Installs: 0. Workspace changes: 0.");
    }
    text
}

fn target_class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut class = ClassDecl::new("EgomemoTerminalLabTarget", class!(NSObject)).unwrap();
        class.add_ivar::<*mut c_void>(RUN_REQUEST);
        unsafe { class.add_method(sel!(perform:), start as extern "C" fn(&Object, Sel, Id)) }
        class.register()
    })
}

extern "C" fn start(object: &Object, _: Sel, _: Id) {
    unsafe {
        let pointer = *object.get_ivar::<*mut c_void>(RUN_REQUEST);
        if let Some(requested) = pointer.cast::<Cell<bool>>().as_ref() {
            requested.set(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_finishes_all_workers_and_removes_command_control_bytes() {
        let output = coordinator(DURATION_MS, "echo \x1b\n harmless", 95);
        assert_eq!(output.matches("100%").count(), 4);
        assert!(output.contains("echo  harmless"));
        assert!(output.contains("SUCCESS"));
        assert!(output.contains("Workspace changes: 0"));
    }
}

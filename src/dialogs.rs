//! Native file dialogs. They run on a helper thread so the window stays responsive, and the result
//! comes back through a channel that the UI polls.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

pub type Pick = Receiver<Option<PathBuf>>;
type Repaint = Arc<dyn Fn() + Send + Sync>;

fn run(repaint: Repaint, f: impl FnOnce() -> Option<PathBuf> + Send + 'static) -> Pick {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
        repaint();
    });
    rx
}

pub fn save_file(dir: Option<PathBuf>, name: String, filter: (&'static str, &'static [&'static str]), repaint: Repaint) -> Pick {
    run(repaint, move || {
        let mut d = rfd::FileDialog::new().set_file_name(name).add_filter(filter.0, filter.1);
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.save_file()
    })
}

pub fn pick_file(dir: Option<PathBuf>, filter: (&'static str, &'static [&'static str]), repaint: Repaint) -> Pick {
    run(repaint, move || {
        let mut d = rfd::FileDialog::new().add_filter(filter.0, filter.1);
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.pick_file()
    })
}

pub fn pick_folder(dir: Option<PathBuf>, repaint: Repaint) -> Pick {
    run(repaint, move || {
        let mut d = rfd::FileDialog::new();
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.pick_folder()
    })
}

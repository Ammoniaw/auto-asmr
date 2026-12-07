use std::io;
use std::path::{self, Path};
use std::process::Command;

fn launch(command: &mut Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    if cfg!(unix) {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    Ok(())
}

pub(super) fn open_folder(path: &Path) -> io::Result<()> {
    let path = path::absolute(path)?;
    if !path.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let opener = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    launch(Command::new(opener).arg(path))
}

pub(super) fn reveal_file(path: &Path) -> io::Result<()> {
    let path = path::absolute(path)?;
    if !path.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::process::CommandExt;

        // Explorer 自己解析命令行，选择文件的格式是 /select,"绝对路径"。
        let mut arg = OsString::from("/select,\"");
        arg.push(path.as_os_str());
        arg.push("\"");
        launch(Command::new("explorer.exe").raw_arg(arg))
    }

    #[cfg(target_os = "macos")]
    {
        launch(Command::new("open").arg("-R").arg(path))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    open_folder(path.parent().ok_or(io::ErrorKind::InvalidInput)?)
}

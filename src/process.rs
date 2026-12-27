//! 外部ツールの検索・起動と、パイプを継承した子孫を含むキャンセル。

use std::path::PathBuf;
use std::process::{Child, Command};
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn find_executable(name: &str) -> Option<PathBuf> {
	#[cfg(windows)]
	let filename = format!("{name}.exe");
	#[cfg(windows)]
	let name = filename.as_str();
	let path = std::env::var_os("PATH").unwrap_or_default();
	let dirs = std::env::split_paths(&path);
	// Finder からの起動では Homebrew の bin が PATH に含まれない場合がある。
	#[cfg(target_os = "macos")]
	let dirs = dirs.chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
	dirs.filter(|dir| dir.is_absolute())
		.map(|dir| dir.join(name))
		.find(|p| {
			#[cfg(unix)]
			{
				use std::os::unix::fs::PermissionsExt;
				p.metadata()
					.is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
			}
			#[cfg(windows)]
			p.is_file()
		})
}

pub(crate) fn tool(name: &str) -> Command {
	let cmd = Command::new(find_executable(name).unwrap_or_else(|| name.into()));
	#[cfg(windows)]
	let mut cmd = cmd;
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		cmd.creation_flags(CREATE_NO_WINDOW);
		if name == "yt-dlp" {
			cmd.args(["--encoding", "utf-8"]);
		}
	}
	cmd
}

pub(crate) struct ChildGroup {
	#[cfg(unix)]
	child: Child,
	#[cfg(windows)]
	job: command_group::GroupChild,
}

impl ChildGroup {
	pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<Self> {
		#[cfg(unix)]
		{
			use std::os::unix::process::CommandExt;
			Ok(Self {
				child: cmd.process_group(0).spawn()?,
			})
		}
		#[cfg(windows)]
		{
			use command_group::CommandGroup;
			// 起動直後の子プロセスも Job Object に所属してから実行させる。
			let job = cmd
				.group()
				.creation_flags(CREATE_NO_WINDOW)
				.kill_on_drop(true)
				.spawn()?;
			Ok(Self { job })
		}
	}

	pub(crate) fn child(&mut self) -> &mut Child {
		#[cfg(unix)]
		{
			&mut self.child
		}
		#[cfg(windows)]
		{
			self.job.inner()
		}
	}

	pub(crate) fn terminate(&mut self, immediate: bool) {
		#[cfg(unix)]
		{
			let pid = self.child.id() as libc::pid_t;
			if !immediate {
				unsafe {
					libc::kill(-pid, libc::SIGTERM);
				}
				let deadline = Instant::now() + Duration::from_secs(1);
				while Instant::now() < deadline {
					if self.child.try_wait().is_ok_and(|s| s.is_some())
						&& unsafe { libc::kill(-pid, 0) } != 0
					{
						return;
					}
					std::thread::sleep(Duration::from_millis(50));
				}
			}
			unsafe {
				libc::kill(-pid, libc::SIGKILL);
			}
		}
		#[cfg(windows)]
		{
			// 親が既に終了していても、パイプを持つ子孫をジョブ単位で停止する。
			let _ = immediate;
			let _ = self.job.kill();
		}
		let _ = self.child().wait();
	}
}

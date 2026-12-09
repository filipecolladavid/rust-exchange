use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, ErrorKind::InvalidData, Write},
    path::PathBuf,
};

use crate::types::Command;

pub struct CommandLog {
    path: PathBuf,
    file: File,
    len: u64,
    /// Test-only switch that makes every `append` fail, to exercise the write-ahead rule
    #[cfg(test)]
    pub(crate) fail_appends: bool,
}

impl CommandLog {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let mut reader = BufReader::new(File::open(&path)?);

        let mut good_len = 0;
        let mut count = 0;
        let mut line = String::new();

        loop {
            line.clear();
            let n = reader.read_line(&mut line)?;
            if n == 0 {
                break;
            }

            let complete = line.ends_with('\n');
            let valid = serde_json::from_str::<Command>(line.trim_end()).is_ok();

            if complete && valid {
                good_len += n as u64;
                count += 1;
                continue;
            }

            line.clear();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            return Err(io::Error::new(InvalidData, "corrupt log"));
        }

        file.set_len(good_len as u64)?;
        Ok(CommandLog {
            path,
            file,
            len: count,
            #[cfg(test)]
            fail_appends: false,
        })
    }

    pub fn append(&mut self, cmd: &Command) -> io::Result<u64> {
        #[cfg(test)]
        if self.fail_appends {
            return Err(io::Error::other("disk full"));
        }

        let mut line = serde_json::to_string(cmd)?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.len += 1;
        Ok(self.len)
    }

    pub fn read_all(&self) -> io::Result<Vec<(u64, Command)>> {
        let reader = BufReader::new(File::open(&self.path)?);
        let mut entries = Vec::new();
        for (i, line) in reader.lines().enumerate() {
            let line = line?;
            let cmd: Command = serde_json::from_str(&line)?;
            entries.push((i as u64 + 1, cmd));
        }

        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs::OpenOptions,
        io::{ErrorKind::InvalidData, Write},
        path::PathBuf,
    };

    use crate::{
        log::CommandLog,
        types::{Command, OrderId, Price, Qty, Side, UserId},
    };

    fn place(user: &str, price: u64) -> Command {
        Command::Place {
            user: UserId(user.into()),
            side: Side::Buy,
            price: Price(price),
            qty: Qty(10),
        }
    }

    fn cancel(user: &str, order_id: u64) -> Command {
        Command::Cancel {
            user: UserId(user.into()),
            order_id: OrderId(order_id),
        }
    }

    fn file_log() -> (tempfile::TempDir, PathBuf, CommandLog) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sym.log");
        let log = CommandLog::open(path.clone()).unwrap();
        (dir, path, log)
    }

    #[test]
    fn new_log_reads_empty() {
        let (_dir, path, log) = file_log();

        assert!(path.exists());
        assert_eq!(log.read_all().unwrap(), vec![]);
    }

    #[test]
    fn append_keeps_the_order() {
        let (_dir, _, mut log) = file_log();

        let first = place("user_1", 1500);
        let second = place("user_2", 1501);
        let third = cancel("user_1", 1);

        assert_eq!(log.append(&first).unwrap(), 1);
        assert_eq!(log.append(&second).unwrap(), 2);
        assert_eq!(log.append(&third).unwrap(), 3);

        assert_eq!(
            log.read_all().unwrap(),
            vec![(1, first), (2, second), (3, third)]
        );
    }

    #[test]
    fn reopened_log_keeps_entries_and_lsn() {
        let (_dir, path, mut log) = file_log();

        let first = place("user_1", 1500);
        let second = place("user_2", 1501);
        let third = cancel("user_1", 1);

        assert_eq!(log.append(&first).unwrap(), 1);
        assert_eq!(log.append(&second).unwrap(), 2);
        assert_eq!(log.append(&third).unwrap(), 3);

        drop(log);

        let mut log = CommandLog::open(path).unwrap();

        assert_eq!(
            log.read_all().unwrap(),
            vec![(1, first), (2, second), (3, third)]
        );

        assert_eq!(log.append(&place("user_1", 1500)).unwrap(), 4);
        assert_eq!(log.read_all().unwrap().len(), 4);
    }

    #[test]
    pub fn partial_tail_is_ignored() {
        let (_dir, path, mut log) = file_log();

        let first = place("user_1", 1500);
        let second = place("user_2", 1501);

        log.append(&first).unwrap();
        log.append(&second).unwrap();

        drop(log);

        // Writes incomplete line
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"{\"Place\":{\"user\":\"us").unwrap();
        drop(file);

        let log = CommandLog::open(path).unwrap();

        assert_eq!(log.read_all().unwrap(), vec![(1, first), (2, second)]);
    }

    #[test]
    pub fn append_after_partial_tail_is_clean() {
        let (_dir, path, mut log) = file_log();

        let first = place("user_1", 1500);
        let second = place("user_2", 1501);

        log.append(&first).unwrap();
        log.append(&second).unwrap();

        drop(log);

        // Writes incomplete line
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"{\"Place\":{\"user\":\"us").unwrap();
        drop(file);

        let mut log = CommandLog::open(path).unwrap();
        let third = place("user_3", 1501);
        log.append(&third).unwrap();

        assert_eq!(
            log.read_all().unwrap(),
            vec![(1, first), (2, second), (3, third)]
        );
    }

    #[test]
    fn corruption_in_the_middle_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sym.log");

        let good = serde_json::to_string(&place("user_1", 1500)).unwrap();
        std::fs::write(&path, format!("{good}\nthis is not json\n{good}\n")).unwrap();

        let result = CommandLog::open(path);

        assert_eq!(result.err().unwrap().kind(), InvalidData);
    }

    #[test]
    fn read_all_does_not_consume_the_log() {
        let (_dir, _, mut log) = file_log();
        log.append(&place("user_1", 1500)).unwrap();

        let first_read = log.read_all().unwrap();
        let second_read = log.read_all().unwrap();

        assert_eq!(first_read, second_read);
    }

    #[test]
    fn append_after_read_continues_the_lsn() {
        let (_dir, _, mut log) = file_log();
        log.append(&place("user_1", 1500)).unwrap();
        log.read_all().unwrap();

        assert_eq!(log.append(&place("user_2", 1501)).unwrap(), 2);
    }
}

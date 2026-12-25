Make jobwatch run jobs, keep a history of them and say how they are doing.

Jobs are described in a JSON file. Each has a name, a command as a list of arguments, a schedule as a cron expression, and optionally a time limit, a number of retries with a pause between them that doubles each time, and how many runs of its history to keep.

- Schedules: the five fields of cron with `*`, lists, ranges, steps, the names of months and of weekdays, and the short forms `@hourly`, `@daily`, `@weekly` and `@monthly`. When both the day of the month and the weekday are restricted, either one is enough, as in cron. For a schedule and a moment, it finds the next run and the runs that were missed since another moment. An expression that can never happen, such as 30 February, is refused when the file is read.
- History: an SQLite file with every attempt of every run: when it was due, when it started and ended, its outcome (succeeded, failed, timed out, or skipped because the previous one was still running), its exit code and the last 4,000 characters of its output. It is safe with two processes at once, old runs are removed as the job says, and a run that was cut off by a crash is found and marked at the next start.
- Running: starts a command without a shell, stops it with everything it started when its time is up, retries as described, and never runs one job twice at the same time.
- Status: for each job the last run, the last success, the next run, how often it succeeded of the last 20 runs, and whether it is overdue, as a table for people and as JSON for programs.

`python3 -m jobwatch run FILE` works until it is stopped with Ctrl+C or SIGTERM and then ends cleanly, `python3 -m jobwatch once FILE NAME` runs one job now, and `python3 -m jobwatch status FILE [--json]` shows the status and exits with 1 when a job is overdue or its last run failed. The README explains the file and the commands, and there is a test that runs two jobs through the command line.

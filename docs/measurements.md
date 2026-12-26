# Measurements

Numbers with their date, their machine and what they don't show. Anything about speed that isn't here is a target.

## Checkpoints by copying

*December 26, 2026. PostgreSQL 17.12 in a container with 4 GB of memory, on a MacBook with an Apple M5 Pro and macOS 27.2. The container ran in Docker's virtual machine, beside other containers that were mostly idle. [The code](../experiments/checkpoints) is thrown away after this and is only kept so that the numbers can be repeated.*

**The question:** can 1 GB be copied, and put back, each within a minute, without disturbing a running app? **The answer is yes, with room to spare.**

The made-up orchard has 1.0 GB in seven tables: 4.2 million harvests, 1.5 million readings of the weather, 60,000 reports with long texts, a table without a key, and one with 15 unusual types. Its indexes are included in the 1.0 GB.

| | Limit | Two processors, 4 runs | Half a processor, 1 run |
|---|---|---|---|
| First copy, over two connections | 60 s | 2.5 to 2.8 s | 6.7 s |
| Everything put back, and compared with the copy | 60 s | 9.2 to 10.7 s | 19.4 s |
| Everything put back while the indexes stay in place | 60 s | 46.7 s, 1 run | |
| Is anything new since the copy? | 2 s | 0.24 to 0.29 s | 0.5 s |
| The same with fingerprints that the server works out | 2 s | 2.0 to 2.3 s | 7.2 s |
| What exactly changed among 4.2 million rows, with 44,000 differences | 2 s for a million | 1.2 to 1.5 s, 3 runs | 2.1 s |
| Only what changed put back, 43,000 rows | | 0.6 to 0.7 s | 1.3 s |
| The slowest write of a busy app during a copy | 1 s | 11 to 13 ms | 152 ms |
| Space for the copy | | 204 MB | |

After everything was put back, the server's own fingerprint of every table was the same as before.

**What we learned**

- **The server knows which rows are new.** PostgreSQL keeps with every row the number of the transaction that wrote it. Asking for the rows written since the copy is eight times faster than fingerprints
- **Indexes are made again after the rows are back,** not kept up to date row by row. That is more than four times faster
- **Half of the app's writes took about 7 instead of 1.5 milliseconds** during the copy, which lasts a few seconds

**What this doesn't show**

- An old computer. Only the server was slowed down, and the program that made the copies always ran on a fast processor
- Databases much larger than 1 GB, or with thousands of tables
- MySQL, SQLite and Redis, which don't keep such a number with each row
- A server that is replaced by another. Its transaction numbers start again, so rows that are new could look old. Rowcomb has to compare the server's and the database's identity first. A login without special rights may read both, which was tried

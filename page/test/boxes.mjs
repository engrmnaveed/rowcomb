// Servers in containers for the tests of the page, and Rowcomb's own server beside them. Everything goes when a test ends, also if it is stopped.
import { execFileSync, spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const docker = (...a) => execFileSync("docker", a, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
export const into = (box, command, input) => execFileSync("docker", ["exec", "-i", box, ...command], { encoding: "utf8", input, stdio: ["pipe", "pipe", "pipe"] }).trim();

/** DuckDB's own program, as scripts/duckdb.sh has fetched it, and a home of Rowcomb in which it is an add-on already. */
const cache = resolve(import.meta.dirname, "../../target/duckdb");
export const duck = (file, sql) => execFileSync(join(cache, "duckdb"), ["-no-init", "-batch", "-no-agent", "-bail", "-list", "-noheader", file], { input: sql, encoding: "utf8", env: { ...process.env, TZ: "UTC" } }).trim();
export function withDuckdb(home) {
  const to = join(home, "state", "addons", `duckdb-${readFileSync(join(cache, "version"), "utf8").split(" ")[0]}`);
  mkdirSync(to, { recursive: true });
  copyFileSync(join(cache, "duckdb"), join(to, "duckdb"));
}

export function boxes(test) {
  const dir = mkdtempSync(join(tmpdir(), `rowcomb-${test}-`)), all = [], servers = [];
  let tidied = false;
  function tidy() {
    if (tidied) return;
    tidied = true;
    for (const s of servers) s.kill();
    for (const b of all) try { docker("rm", "-f", b); } catch { /* It is gone already. */ }
    rmSync(dir, { recursive: true, force: true });
  }
  for (const s of ["SIGINT", "SIGTERM"]) process.on(s, () => { tidy(); process.exit(1); });
  async function start(name, image, port, options, command, ready) {
    const box = `rowcomb-test-${test}-${name}-${process.pid}`;
    all.push(box);
    docker("run", "-d", "--rm", "--name", box, "--memory", "1g", "-p", `127.0.0.1::${port}`, ...options, image, ...command);
    const at = docker("port", box, String(port)).split("\n")[0].split(":").pop();
    for (const start = Date.now(); ; await sleep(250)) {
      try { ready(box); return [box, at]; } catch (e) { if (Date.now() - start > 90_000) throw new Error(`${name} never answered: ${e.stderr ?? e}`); }
    }
  }
  const own = {
    dir, tidy,
    postgres: async () => {
      const c = ["psql", "-h", "127.0.0.1", "-U", "postgres", "-d", "orchard_dev", "-qAtX", "-v", "ON_ERROR_STOP=1"];
      const [box, port] = await start("postgres", "postgres:17-alpine", 5432, ["-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-e", "POSTGRES_DB=orchard_dev"], ["-c", "fsync=off"], (b) => into(b, [...c, "-c", "select 1"]));
      return { box, address: `postgres://postgres@localhost:${port}/orchard_dev`, ask: (sql) => into(box, c, sql) };
    },
    mysql: async (image, client) => {
      const c = [client, "-h", "127.0.0.1", "-uroot", "-ps3cret", "--default-character-set=utf8mb4", "-N", "-B", "orchard"];
      const [box, port] = await start(client, image, 3306, ["-e", "MYSQL_ROOT_PASSWORD=s3cret", "-e", "MYSQL_DATABASE=orchard", "--tmpfs", "/var/lib/mysql"], [], (b) => into(b, [...c, "-e", "select 1"]));
      return { box, address: `mysql://root:s3cret@127.0.0.1:${port}/orchard`, ask: (sql) => into(box, c, sql) };
    },
    mongo: async () => {
      const c = ["mongosh", "--quiet", "--norc", "orchard_dev", "--eval"];
      const [box, port] = await start("mongo", "mongo:8.0", 27017, ["--tmpfs", "/data/db"], ["mongod", "--bind_ip_all", "--wiredTigerCacheSizeGB", "0.25"], (b) => into(b, [...c, "db.runCommand({ping: 1}).ok"]));
      return { box, address: `mongodb://localhost:${port}/orchard_dev`, ask: (js) => into(box, [...c, js]) };
    },
    /** Rowcomb in a project with these addresses, asked as the page asks. */
    rowcomb: async (program, name, addresses) => {
      const at = join(dir, name), env = { ...process.env, ROWCOMB_HOME: join(dir, `${name}-home`) };
      mkdirSync(join(at, ".git"), { recursive: true });
      writeFileSync(join(at, ".env"), addresses.map((a, i) => `DATABASE_URL${i ? `_${i + 1}` : ""}=${a}\n`).join(""));
      const cli = (...a) => JSON.parse(execFileSync(resolve(program), a, { cwd: at, env, encoding: "utf8" }));
      servers.push(spawn(resolve(program), ["serve", "--quiet", "--port", "0"], { cwd: at, env, stdio: "ignore" }));
      let link;
      for (const start = Date.now(); !link; await sleep(50)) { try { link = cli("page", "--link").url; } catch (e) { if (Date.now() - start > 15_000) throw e; } }
      const opened = await fetch(link, { redirect: "manual" }), cookie = opened.headers.get("set-cookie").split(";")[0], secret = opened.headers.get("location").split("#")[1], origin = new URL(link).origin;
      const api = async (what, body = {}) => {
        const r = await fetch(`${origin}/api/${what}`, { method: "POST", headers: { "Content-Type": "application/json", "X-Rowcomb": secret, Cookie: cookie, Origin: origin }, body: JSON.stringify(body) }), said = await r.json();
        if (!r.ok) throw new Error(said.why);
        return said;
      };
      return { at, cli, api, names: (await api("start")).databases.map((d) => d.name) };
    },
  };
  return own;
}
/** Runs all jobs, so many at a time, and says what failed. Each has a name in front, and `only` picks one of them, for trying something out. */
export async function all(named, beside, done, only = process.argv[3]) {
  const jobs = named.filter(([name]) => !only || name === only).map(([, job]) => job), results = [], left = [...jobs];
  if (!jobs.length) throw new Error(`There is no ${only}`);
  await Promise.all(Array.from({ length: beside }, async () => { for (let j = left.shift(); j; j = left.shift()) results.push(...await Promise.allSettled([j()])); }));
  const failed = results.filter((d) => d.status === "rejected");
  for (const f of failed) console.error(f.reason);
  if (failed.length || results.length !== jobs.length) process.exitCode = 1; else console.log(only ? `Only ${only}` : done);
}

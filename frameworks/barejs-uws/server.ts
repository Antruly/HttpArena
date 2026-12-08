import cluster from "node:cluster";
import { existsSync, readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import os from "node:os";
import { setTimeout as delay } from "node:timers/promises";
import Handlebars from "handlebars";
import { Pool } from "pg";
import { BareJS, compress, staticFile, type Context } from "barejs";

const require = createRequire(import.meta.url);

type Item = {
  id: number;
  name: string;
  category: string;
  price: number;
  quantity: number;
  active: boolean;
  tags: string[];
  rating: { score: number; count: number };
};

type DatabaseItem = Omit<Item, "rating"> & {
  tags: string[] | unknown;
  rating_score: number;
  rating_count: number;
};

type Fortune = { id: number; message: string };

function cpuCount(): number {
  try {
    const [quota, period] = readFileSync("/sys/fs/cgroup/cpu.max", "utf8").trim().split(" ");
    if (quota !== "max") {
      const limited = Math.floor(Number(quota) / Number(period));
      if (limited >= 1) return limited;
    }
  } catch {}
  return os.availableParallelism ? os.availableParallelism() : os.cpus().length;
}

function loadDataset(): Item[] {
  try {
    const raw = readFileSync(process.env.DATASET_PATH || "/data/dataset.json", "utf8");
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as Item[]) : [];
  } catch {
    return [];
  }
}

function integer(value: string | null | undefined, fallback: number): number {
  const parsed = Number.parseInt(value ?? "", 10);
  return Number.isFinite(parsed) ? parsed : fallback;
}

function sumQuery(query: Record<string, string>): number {
  let sum = 0;
  for (const key in query) {
    const parsed = Number.parseInt(query[key]!, 10);
    if (Number.isFinite(parsed)) sum += parsed;
  }
  return sum;
}

function itemFromDatabase(row: DatabaseItem): Item {
  return {
    id: row.id,
    name: row.name,
    category: row.category,
    price: row.price,
    quantity: row.quantity,
    active: row.active,
    tags: row.tags as string[],
    rating: { score: row.rating_score, count: row.rating_count },
  };
}

const STATIC_MIME: Record<string, string> = {
  css: "text/css",
  js: "application/javascript",
  html: "text/html",
  woff2: "font/woff2",
  svg: "image/svg+xml",
  webp: "image/webp",
  json: "application/json",
};

function pickPrecompressedEncoding(accept: string | null): "br" | "gzip" | null {
  if (!accept) return null;
  for (const part of accept.split(",")) {
    const [name, ...params] = part.trim().split(";");
    const enc = name!.trim().toLowerCase();
    if (enc !== "br" && enc !== "gzip") continue;
    const q = params.find((p) => p.trim().startsWith("q="));
    if (q && Number.parseFloat(q.trim().slice(2)) <= 0) continue;
    return enc;
  }
  return null;
}

function buildApp() {
  const dataset = loadDataset();
  const workerCount = Math.max(1, integer(process.env.BARE_WORKERS, cpuCount()));
  const totalMax = Math.min(integer(process.env.DATABASE_MAX_CONN, 256) || 256, 240);
  const perWorker = Math.max(1, Math.floor(totalMax / workerCount));
  const databaseUrl = process.env.DATABASE_URL;
  const pool = databaseUrl ? new Pool({ connectionString: databaseUrl, max: perWorker }) : undefined;

  const fortunesSource = readFileSync("/app/views/fortunes.hbs", "utf8");
  const renderFortunes = Handlebars.compile(fortunesSource);
  const RUNTIME_FORTUNE = "Additional fortune added at request time.";

  // Built-in BareJS static file handler (disk validation per request, no URL rewrite allocation)
  const bareStatic = staticFile("/data", { etag: false, cacheMetadata: false });

  const serveStatic = async (ctx: Context) => {
    const name = ctx.params.name || "";
    if (name.length === 0 || name.includes("/") || name.includes("..")) {
      return new Response("Not Found", { status: 404, headers: { "content-type": "text/plain" } });
    }

    // Standard rule allows selecting pre-compressed .br/.gz variants on disk off Accept-Encoding
    const encoding = pickPrecompressedEncoding(ctx.req.headers.get("accept-encoding"));
    if (encoding) {
      const encodedPath = `/data/static/${name}${encoding === "br" ? ".br" : ".gz"}`;
      try {
        const bytes = await readFile(encodedPath);
        const dot = name.lastIndexOf(".");
        const type =
          (dot > 0 && STATIC_MIME[name.slice(dot + 1)]) || "application/octet-stream";
        return new Response(bytes, {
          headers: { "content-type": type, "content-encoding": encoding },
        });
      } catch {}
    }

    const res = await bareStatic(ctx, () =>
      new Response("Not Found", { status: 404, headers: { "content-type": "text/plain" } }),
    );
    if (res instanceof Response && res.headers.has("content-length")) {
      const headers = new Headers(res.headers);
      headers.delete("content-length");
      return new Response(res.body, { status: res.status, headers });
    }
    return res;
  };

  const jsonHandler = (ctx: Context) => {
    const count = Math.min(Math.max(0, integer(ctx.params.count, 0)), dataset.length);
    const m = integer(ctx.query.m, 1) || 1;
    const items = new Array<Item & { total: number }>(count);
    for (let i = 0; i < count; i++) {
      const d = dataset[i]!;
      items[i] = {
        id: d.id,
        name: d.name,
        category: d.category,
        price: d.price,
        quantity: d.quantity,
        active: d.active,
        tags: d.tags,
        rating: d.rating,
        total: d.price * d.quantity * m,
      };
    }
    return { items, count };
  };

  const echoHandler = async (ctx: Context) => {
    const buf = await ctx.req.arrayBuffer();
    return new Response(buf, {
      headers: { "content-type": "application/octet-stream" },
    });
  };

  const specHeadersHandler = async (ctx: Context) => {
    if (ctx.req.method === "POST") {
      await ctx.req.arrayBuffer();
    }
    let out = "";
    ctx.req.headers.forEach((value, name) => {
      out += `${name}: ${value}\n`;
    });
    return out;
  };

  const app = new BareJS();

  app.get("/pipeline", () => "ok");

  app.get("/delay/:ms", async (ctx: Context) => {
    const ms = Math.max(0, integer(ctx.params.ms, 0));
    if (ms > 0) await delay(ms);
    return String(ms);
  });

  app.get("/baseline11", (ctx: Context) => String(sumQuery(ctx.query)));

  app.post("/baseline11", async (ctx: Context) => {
    const text = (await ctx.req.text()).trim();
    const n = Number.parseInt(text, 10);
    const total = sumQuery(ctx.query) + (Number.isFinite(n) ? n : 0);
    return String(total);
  });

  app.get("/baseline2", (ctx: Context) => String(sumQuery(ctx.query)));

  // Built-in BareJS compression middleware scoped to /json/:count
  app.get(
    "/json/:count",
    compress({ encodings: ["gzip", "br"], level: 1 }),
    jsonHandler,
  );

  app.post("/echo", echoHandler);

  app.get("/static/:name", serveStatic);

  app.get("/async-db", async (ctx: Context) => {
    if (!pool) return { items: [], count: 0 };
    const min = integer(ctx.query.min, 10);
    const max = integer(ctx.query.max, 50);
    const limit = Math.min(50, Math.max(1, integer(ctx.query.limit, 50)));
    try {
      const result = await pool.query<DatabaseItem>(
        "SELECT id, name, category, price, quantity, active, tags, rating_score, rating_count FROM items WHERE price BETWEEN $1 AND $2 LIMIT $3",
        [min, max, limit],
      );
      const items = result.rows.map(itemFromDatabase);
      return { items, count: items.length };
    } catch {
      return { items: [], count: 0 };
    }
  });

  app.get("/fortunes", async () => {
    if (!pool) {
      return new Response("DB not available", {
        status: 500,
        headers: { "content-type": "text/plain" },
      });
    }
    try {
      const result = await pool.query<Fortune>("SELECT id, message FROM fortune");
      const fortunes = result.rows.map((r) => ({ id: r.id, message: r.message }));
      fortunes.push({ id: 0, message: RUNTIME_FORTUNE });
      fortunes.sort((a, b) => (a.message < b.message ? -1 : a.message > b.message ? 1 : 0));
      return new Response(renderFortunes({ fortunes }), {
        headers: { "content-type": "text/html; charset=utf-8" },
      });
    } catch {
      return new Response("query failed", {
        status: 500,
        headers: { "content-type": "text/plain" },
      });
    }
  });

  // Compliance route (/spec)
  app.get("/spec", () => "spec ok");
  app.head("/spec", () => new Response(null, { status: 200, headers: { "content-type": "text/plain" } }));
  app.options("/spec", async (ctx: Context) => {
    await ctx.req.arrayBuffer();
    return new Response(null, {
      status: 200,
      headers: { allow: "GET, HEAD, POST, OPTIONS" },
    });
  });
  app.post("/spec", echoHandler);
  app.get("/spec/headers", specHeadersHandler);
  app.post("/spec/headers", specHeadersHandler);

  // Native BareJS WebSocket route (/ws)
  app.ws("/ws", {
    message(ws, message) {
      ws.send(message);
    },
  });

  app.compile();
  return app;
}

const STATUS_LINES: Record<number, string> = {
  200: "200 OK",
  204: "204 No Content",
  400: "400 Bad Request",
  404: "404 Not Found",
  405: "405 Method Not Allowed",
  413: "413 Payload Too Large",
  500: "500 Internal Server Error",
};

function startTlsListener(app: BareJS): void {
  const uWS = require("uWebSockets.js");
  const sslApp = uWS.SSLApp({
    key_file_name: "/certs/server.key",
    cert_file_name: "/certs/server.crt",
  });

  const maxBody = 128 * 1024 * 1024;

  sslApp.any("/*", (res: any, req: any) => {
    let aborted = false;
    res.onAborted(() => {
      aborted = true;
    });

    const method = req.getMethod().toUpperCase();
    const urlPath = req.getUrl();
    const queryStr = req.getQuery();
    const headers: Record<string, string> = {};
    req.forEach((k: string, v: string) => {
      headers[k] = v;
    });
    const host = headers["host"] || "localhost";
    const fullUrl = `https://${host}${urlPath}${queryStr ? `?${queryStr}` : ""}`;

    const dispatch = (bodyBuf?: Buffer) => {
      if (aborted) return;
      const webReq = new Request(fullUrl, {
        method,
        headers,
        body: bodyBuf && bodyBuf.length > 0 ? (bodyBuf as any) : undefined,
      });
      Promise.resolve(app.fetch(webReq))
        .then(async (webRes) => {
          if (aborted) return;
          const body = webRes.body ? Buffer.from(await webRes.arrayBuffer()) : undefined;
          if (aborted) return;
          res.cork(() => {
            res.writeStatus(STATUS_LINES[webRes.status] || String(webRes.status));
            webRes.headers.forEach((v, k) => {
              if (k !== "content-length" && k !== "transfer-encoding") {
                res.writeHeader(k, v);
              }
            });
            res.end(body ?? "");
          });
        })
        .catch(() => {
          if (!aborted) {
            res.cork(() => {
              res.writeStatus("500 Internal Server Error").end("Internal Server Error");
            });
          }
        });
    };

    if (method === "GET" || method === "HEAD") {
      dispatch();
      return;
    }

    const chunks: Buffer[] = [];
    let totalLen = 0;
    let rejected = false;
    res.onData((ab: ArrayBuffer, isLast: boolean) => {
      if (aborted || rejected) return;
      const chunk = Buffer.from(new Uint8Array(ab));
      totalLen += chunk.length;
      if (totalLen > maxBody) {
        rejected = true;
        res.cork(() => {
          res.writeStatus("413 Payload Too Large").end("Payload Too Large");
        });
        return;
      }
      if (chunk.length > 0) chunks.push(chunk);
      if (isLast) {
        dispatch(chunks.length === 0 ? undefined : chunks.length === 1 ? chunks[0] : Buffer.concat(chunks));
      }
    });
  });

  sslApp.listen("0.0.0.0", 8081, () => {});
}

function runWorker(): void {
  const app = buildApp();

  // Primary HTTP/1.1 + WebSocket listener on :8080 via BareJS built-in uWebSockets.js driver
  app.listen(8080, "0.0.0.0", true, {
    engine: "uws",
    maxRequestBodySize: 128 * 1024 * 1024,
  });

  if (existsSync("/certs/server.key") && existsSync("/certs/server.crt")) {
    startTlsListener(app);
  }
}

if (cluster.isPrimary) {
  const workers = cpuCount();
  for (let i = 0; i < workers; i++) {
    cluster.fork({ BARE_WORKERS: String(workers) });
  }
} else {
  runWorker();
}

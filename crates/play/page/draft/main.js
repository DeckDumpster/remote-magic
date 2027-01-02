// `/draft` starts drafts and lists those under way; `/draft/{id}` is one of them.
import { draft } from "./board.js";
import { start } from "./start.js";

const id = location.pathname.match(/^\/draft\/([^/]+)/)?.[1];
if (id) draft(id);
else start();

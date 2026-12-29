/** Run native input measurements with the production React reconciler. */
import { main } from "../shared-host/cli.ts";

await main(process.cwd(), import.meta.filename, process.argv.slice(2));

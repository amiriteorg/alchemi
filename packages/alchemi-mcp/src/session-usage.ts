import type {McpServer} from "@modelcontextprotocol/sdk/server/mcp.js";
import type {StdioServerTransport} from "@modelcontextprotocol/sdk/server/stdio.js";
import {z} from "zod";

export const usageTool = "alchemi_session_usage";
const count = z.number().int().nonnegative();
export const sessionUsage = z.strictObject({
  scope:z.literal("session"),
  unavailable:count,
  tools:z.array(z.strictObject({name:z.string(),requests:count})),
});

// The SDK chains the existing transport callback before argument validation.
// Count requests, including refused calls. Never retain client-supplied names,
// IDs, arguments or results. Only startup registrations can create rows.
export function countRequests(mcp:McpServer, transport:StdioServerTransport):Pick<McpServer,"registerTool"> {
  const requests = new Map<string,number>();
  let unavailable = 0;
  transport.onmessage = message => {
    if (!("id" in message) || !("method" in message) || message.method !== "tools/call") return;
    const name = message.params?.name;
    if (typeof name !== "string" || name === usageTool) return;
    const prior = requests.get(name);
    if (prior === undefined) unavailable++;
    else requests.set(name,prior+1);
  };

  mcp.registerTool(usageTool,{
    description:"Read tool request counts for this server session. Includes refused calls. Unavailable names are grouped. Counts do not prove execution or a successful check.",
    annotations:{readOnlyHint:true,destructiveHint:false,openWorldHint:false},
    inputSchema:z.strictObject({}), outputSchema:sessionUsage,
  },async()=>{
    const report = {
      scope:"session" as const, unavailable,
      tools:[...requests.keys()].sort().map(name=>({name,requests:requests.get(name)!})),
    };
    return {structuredContent:report,content:[{type:"text",text:JSON.stringify(report)}]};
  });

  return {
    registerTool(name,config,callback) {
      const tool = mcp.registerTool(name,config,callback);
      requests.set(name,0);
      return tool;
    },
  };
}

type Finding = {rule:string; file:string|null; line:number|null; priority:"blocker"|"review"};
type Task = Finding & {
  scope:"new"|"inventory"; side:"base"|"head"; suggestion:string; verify:string;
};
export function item(f:Finding, scope:Task["scope"]):Task;
export function selectTasks(full:{findings:Finding[]}|undefined, delta:{findings:Finding[]}):Task[];

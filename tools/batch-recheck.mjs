// Recheck only confirmed moves, never failed tests at a stable revision.
// scan() must use a fresh inventory and the original operator approvals.
export async function recheckMoved(config,results,tips,head,scan,sample) {
  const rechecks=[];
  const moved=config.projects.filter(({name,id})=>{
    const brief=results.get(name)?.brief;
    const requested=tips.get(name)?.head;
    if (!requested || !brief?.head || brief.verdict==="incomplete" || brief.head===requested) return false;
    rechecks.push({repository:config.owner+"/"+name,id,previous:brief.head,requested});
    // A rewind or failed retry must never bring back the original evidence.
    results.delete(name);
    return true;
  });
  if (!moved.length) return {results,tips,rechecks};

  const pinned=async repository=>{
    const current=await head(repository);
    if (current!==tips.get(repository.split("/")[1])?.head) throw Error("Branch moved again");
    return current;
  };
  const retry=await scan(moved,pinned);
  for (const [name,result] of retry??[]) results.set(name,result);

  // Other projects may have changed during the extra work. Keep earlier
  // identity and access failures even if the final lookup succeeds.
  const final=await sample();
  for (const [name,tip] of tips) if (!tip.head) final.set(name,tip);
  return {results,tips:final,rechecks};
}

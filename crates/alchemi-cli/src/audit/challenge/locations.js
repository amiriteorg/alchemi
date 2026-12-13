// Both reports display the original findings, even when the candidate
// tests detect every mutation. Locations and trial outcomes are independent.
function showLocations(original,current,openTrial) {
  const review=original.review;
  if(!review)return;
  const panel=byId("locations");
  panel.hidden=false;
  const sampled=review.targets.filter(t=>t.trials.length).length;
  panel.append(el("h2","Review locations"),
    el("p",sampled+" of "+review.targets.length+" sampled · Review findings remain open. Testing a change cannot confirm or dismiss a finding.","muted"));
  if(review.sarifIntegrity){
    const proof=review.sarifIntegrity;
    const scope=proof.scope==="web"?"All current web sources included":"Listed files only";
    panel.append(el("p","SHA-256 matched · "+count(proof.files,"file")+" · "+scope,"mono"));
  }
  for(const t of review.targets){
    const row=el("article",""),head=el("div","","row");
    const location=t.file+":"+t.line+(t.endLine===t.line?"":"–"+t.endLine);
    head.append(el("h3",location),el("span",t.priority,"tag "+t.priority));
    row.append(head,el("p",t.evidence));
    if(!t.trials.length){
      const reason=t.available===null?"Original checks incomplete":
        t.available===0?"No eligible operator":"Outside the sample limit";
      row.append(el("strong","Untested · "+reason));
    }else{
      row.append(el("small",t.trials.length+" of "+count(t.available,"operator")+" sampled"));
      const links=el("div","","trial-links");
      for(const i of t.trials){
        const trial=current.trials[i];
        const state=trial.witnesses.length?"Confirmed gap":trial.result==="survived"?"Survived":
          trial.result==="detected"?"Detected":"Inconclusive";
        const label="Trial "+(i+1)+" · "+state;
        const link=el("button",label);
        link.setAttribute("aria-label",label+" at "+location);
        link.onclick=()=>openTrial(i);
        links.append(link,el("span",label,"print-trial"));
      }
      row.append(links);
    }
    panel.append(row);
  }
  panel.append(el("small","REVIEW INPUTS  /  "+review.id.slice(0,12)));
}

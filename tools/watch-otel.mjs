// Operator opt-in only. Construct OTLP/HTTP JSON from counts and timing.
// Never serialize a project, error, plan, approval, image or environment.
import {randomBytes,randomUUID} from "node:crypto";
import {request} from "node:http";
import {connect} from "node:net";

const attribute=(key,stringValue)=>({key,value:{stringValue}});
// Keep independent workers distinct without a persistent host or plan ID.
let resource;
const scope={name:"alchemi.watch"};
const unavailable=()=>({metrics:"unavailable",traces:"unavailable"});

function accepted(response,signal) {
  if (!response || typeof response!=="object" || Array.isArray(response)) return "unavailable";
  if (Object.keys(response).some(k=>k!=="partialSuccess")) return "unavailable";
  if (!Object.hasOwn(response,"partialSuccess")) return "accepted";
  const partial=response.partialSuccess;
  const key=signal==="metrics"?"rejectedDataPoints":"rejectedSpans";
  if (!partial || typeof partial!=="object" || Array.isArray(partial) ||
      Object.keys(partial).some(k=>k!==key && k!=="errorMessage")) return "unavailable";
  const count=Object.hasOwn(partial,key)?partial[key]:0;
  if ((typeof count!=="string" && !Number.isSafeInteger(count)) ||
      !/^(?:0|[1-9]\d{0,18})$/.test(count) ||
      (Object.hasOwn(partial,"errorMessage") && typeof partial.errorMessage!=="string")) return "unavailable";
  return partial.errorMessage || ![0,"0"].includes(count)?"partial":"accepted";
}

// Connect directly to a numeric loopback address, bypassing global proxy
// agents and DNS. No redirect, credentials, retry, or collector text in logs.
function send(port,signal,payload) {
  return new Promise(resolve=>{
    const body=JSON.stringify(payload);
    const req=request({
      host:"127.0.0.1",port,path:"/v1/"+signal,method:"POST",
      createConnection:()=>connect({host:"127.0.0.1",port}),
      headers:{"Content-Type":"application/json","Content-Length":Buffer.byteLength(body),Connection:"close"},
      maxHeaderSize:8192,
    });
    let done=false;
    const finish=(state="unavailable")=>{
      if (done) return;
      done=true;
      clearTimeout(timer);
      req.destroy();
      resolve(state);
    };
    const timer=setTimeout(()=>finish(),2000);
    req.on("error",()=>finish());
    req.on("upgrade",(_,socket)=>{socket.destroy();finish();});
    req.on("response",res=>{
      res.on("error",()=>finish());
      if (res.statusCode!==200 || !/^application\/json(?:;|$)/i.test(res.headers["content-type"]??""))
        return finish();
      const parts=[];
      let bytes=0;
      res.on("data",chunk=>{
        bytes+=chunk.length;
        if (bytes>8192) return finish();
        parts.push(chunk);
      });
      res.on("end",()=>{
        try {finish(accepted(JSON.parse(Buffer.concat(parts).toString("utf8")),signal));}
        catch {finish();}
      });
      res.on("close",()=>finish());
    });
    req.end(body);
  }).catch(()=>"unavailable");
}

function gauges(result,timeUnixNano,seconds) {
  const metrics=[];
  const point=(asDouble,attributes=[])=>({timeUnixNano,attributes,asDouble});
  const gauge=(name,unit,dataPoints)=>metrics.push({name:"alchemi.watch."+name,unit,gauge:{dataPoints}});
  gauge("poll.duration","s",[point(seconds)]);
  gauge("poll.failed","1",[point(result?0:1)]);
  if (result) {
    const {projects,refreshed}=result;
    const observed=Date.parse(result.finishedAt);
    const perProject=select=>projects.map((row,i)=>point(select(row),[attribute("alchemi.slot",String(i+1))]));
    gauge("refreshed","{project}",[point(refreshed)]);
    gauge("projects","{project}",["clear","attention","incomplete"].map((state,code)=>
      point(projects.filter(p=>p.exitCode===code).length,[attribute("alchemi.outcome",state)])));
    gauge("project.exit_code","1",perProject(p=>p.exitCode));
    gauge("project.image_issue","1",perProject(p=>p.imageIssue?1:0));
    // A withdrawn review has a generation time too. This is the age of
    // the delivery, never proof that a test ran or a commit is current.
    gauge("project.delivery.age","s",perProject(p=>Math.max(0,observed-Date.parse(p.generatedAt))/1000));
  }
  return {resourceMetrics:[{resource,scopeMetrics:[{scope,metrics}]}]};
}

export function startPoll(port) {
  const wall=BigInt(Date.now())*1000000n;
  const start=process.hrtime.bigint();
  const phases=[];
  let current={name:"prepare",offset:0n};
  function phase(name) {
    const end=process.hrtime.bigint()-start;
    phases.push({...current,end});
    current={name,offset:end};
    return end;
  }
  async function finish(result) {
    try {
      const elapsed=phase("done");
      resource??={attributes:[attribute("service.name","alchemi-watch"),attribute("service.instance.id",randomUUID())]};
      const time=offset=>(wall+offset).toString();
      const traceId=randomBytes(16).toString("hex");
      const span=(name,offset,end,failed)=>({
        traceId,spanId:randomBytes(8).toString("hex"),name:"alchemi.watch."+name,kind:1,
        startTimeUnixNano:time(offset),endTimeUnixNano:time(end),status:{code:failed?2:0},
      });
      const root=span("poll",0n,elapsed,!result);
      root.attributes=[attribute("alchemi.outcome",result?["clear","attention","incomplete"][result.exitCode]:"failed")];
      const spans=[root,...phases.map(({name,offset,end},i)=>({
        ...span(name,offset,end,!result && i===phases.length-1),parentSpanId:root.spanId,
      }))];
      const [metrics,traces]=await Promise.all([
        send(port,"metrics",gauges(result,time(elapsed),Number(elapsed)/1e9)),
        send(port,"traces",{resourceSpans:[{resource,scopeSpans:[{scope,spans}]}]}),
      ]);
      return {metrics,traces};
    } catch {return unavailable();}
  }
  return {phase,finish};
}

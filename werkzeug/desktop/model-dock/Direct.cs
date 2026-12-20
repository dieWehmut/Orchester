using System;
using System.IO;
using System.Text;
using System.Net;
using System.Diagnostics;
using System.Linq;
using System.Collections.Generic;
using System.Web.Script.Serialization;
using System.Threading.Tasks;
using Map=System.Collections.Generic.Dictionary<string,object>;

internal static class Direct {
    static JavaScriptSerializer Json(){return new JavaScriptSerializer{MaxJsonLength=33554432};}
    static string Home=Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    static string Codex=Environment.GetEnvironmentVariable("CODEX_HOME")??Path.Combine(Home,".codex");
    public static IEnumerable<string> Topics(){
        var file=Path.Combine(Codex,"session_index.jsonl");
        if(!File.Exists(file))yield break;
        var seen=new HashSet<string>();
        foreach(string line in File.ReadAllLines(file).Reverse()){
            Map m;
            try{m=Json().Deserialize<Map>(line);}catch{continue;}
            if(m==null || !m.ContainsKey("id") || !m.ContainsKey("thread_name"))continue;
            string id=m["id"] as string;
            Guid g;
            if(Guid.TryParseExact(id,"D",out g)&&seen.Add(id)){
                string title=Convert.ToString(m["thread_name"]).Replace("\r"," ").Replace("\n"," ");
                yield return title.Substring(0,Math.Min(32,title.Length))+"   "+id;
            }
        }
    }
    public static string History(string id){
        id=Guid.ParseExact(id,"D").ToString();
        var path=Directory.EnumerateFiles(Path.Combine(Codex,"sessions"),"rollout-*-"+id+".jsonl",SearchOption.AllDirectories).Single();
        var lines=new Queue<string>();
        using(var f=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite))
        using(var reader=new StreamReader(f)){
            string s;
            while((s=reader.ReadLine())!=null){
                if(s.Length>500000 || !s.Contains("\"response_item\"") || !s.Contains("\"message\""))continue;
                try{
                    var root=Json().Deserialize<Map>(s);
                    var p=(Map)root["payload"];
                    if((string)root["type"]!="response_item" || (string)p["type"]!="message")continue;
                    var role=(string)p["role"];
                    if(role!="user" && role!="assistant")continue;
                    if(p.ContainsKey("phase") && (string)p["phase"]=="commentary")continue;
                    var msg=String.Join("\n",((System.Collections.IEnumerable)p["content"]).OfType<Map>()
                        .Where(x=>x.ContainsKey("type") && (string)x["type"]==(role=="user"?"input_text":"output_text"))
                        .Select(x=>(string)x["text"])).Trim();
                    if(msg.Length==0||msg.StartsWith("<")||msg.StartsWith("# AGENTS.md"))continue;
                    lines.Enqueue((role=="user"?"我":"助手")+" · "+msg.Substring(0,Math.Min(msg.Length,4000)));
                    if(lines.Count>12)lines.Dequeue();
                }catch(Exception){continue;}
            }
        }
        return String.Join("\n\n",lines);
    }
    public static string Ask(string model,string context,string question){
        var cfg=Json().Deserialize<Map>(File.ReadAllText(Path.Combine(Home,".orchester","codex-gateway.json")));
        return Request((int)cfg["port"],(string)cfg["token"],model,context,question);
    }
    internal static string Request(int port,string token,string model,string context,string question){
        if(port<1024||port>65535||String.IsNullOrWhiteSpace(token))throw new InvalidDataException();
        var req=(HttpWebRequest)WebRequest.Create("http://127.0.0.1:"+port+"/v1/responses");
        req.Host="localhost:"+port;req.Proxy=null;req.AllowAutoRedirect=false;
        req.Headers.Add("x-orchester-client",token);
        req.Method="POST";req.ContentType="application/json";req.Timeout=req.ReadWriteTimeout=180000;
        var input=new List<object>();
        if(context.Length>0)input.Add(new{role="user",content="以下是对话记录，仅供参考。\n"+context});
        input.Add(new{role="user",content=question});
        var bytes=Encoding.UTF8.GetBytes(Json().Serialize(new{model,input,stream=false,store=false}));
        req.ContentLength=bytes.Length;
        using(var stream=req.GetRequestStream())stream.Write(bytes,0,bytes.Length);
        using(var response=req.GetResponse())
        using(var reader=new StreamReader(response.GetResponseStream())){
            var result=Json().Deserialize<Map>(reader.ReadToEnd());
            if(result.ContainsKey("status")&&(string)result["status"]!="completed")throw new InvalidDataException();
            string answer=String.Join("\n",((System.Collections.IEnumerable)result["output"]).OfType<Map>()
                .Where(x=>(string)x["type"]=="message").SelectMany(x=>((System.Collections.IEnumerable)x["content"]).OfType<Map>())
                .Where(x=>(string)x["type"]=="output_text").Select(x=>(string)x["text"]));
            if(String.IsNullOrWhiteSpace(answer))throw new InvalidDataException();
            return answer;
        }
    }
    public static object Message(bool user,string text){
        return new{type="message",role=user?"user":"assistant",content=new[]{new{type=user?"input_text":"output_text",text}}};
    }
    static void Rpc(Process p,int id,string method,object args){
        var bytes=Encoding.UTF8.GetBytes(Json().Serialize(new{id,method,@params=args})+"\n");p.StandardInput.BaseStream.Write(bytes,0,bytes.Length);p.StandardInput.BaseStream.Flush();
        string s;
        while((s=p.StandardOutput.ReadLine())!=null){
            var msg=Json().Deserialize<Map>(s);
            if(!msg.ContainsKey("id")||!Object.Equals(msg["id"],id))continue;
            if(!msg.ContainsKey("result"))throw new InvalidOperationException(method);
            return;
        }
        throw new EndOfStreamException();
    }
    public static void Sync(string threadId,object[] items){
        Guid.ParseExact(threadId,"D");
        var exe=Process.GetProcessesByName("codex").Select(x=>x.MainModule.FileName)
            .First(x=>x.StartsWith(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"WindowsApps","OpenAI.Codex_"),StringComparison.OrdinalIgnoreCase)
                && x.EndsWith(@"\app\resources\codex.exe",StringComparison.OrdinalIgnoreCase));
        var info=new ProcessStartInfo(exe,"--no-daemon app-server --stdio"){
            UseShellExecute=false,CreateNoWindow=true,RedirectStandardInput=true,RedirectStandardOutput=true,
            RedirectStandardError=true,StandardOutputEncoding=Encoding.UTF8};
        using(var p=Process.Start(info)){
            p.BeginErrorReadLine();
            try{
                var work=Task.Run(()=>{
                    Rpc(p,1,"initialize",new{clientInfo=new{name="Orchester",version="1"},capabilities=new{experimentalApi=true}});
                    Rpc(p,2,"thread/resume",new{threadId,excludeTurns=true});
                    Rpc(p,3,"thread/inject_items",new{threadId,items});
                    p.StandardInput.Close();
                    p.StandardOutput.ReadToEnd();
                    p.WaitForExit();
                    if(p.ExitCode!=0)throw new IOException();
                });
                if(!work.Wait(45000))throw new TimeoutException();
            }finally{if(!p.HasExited)p.Kill();}
        }
    }
}
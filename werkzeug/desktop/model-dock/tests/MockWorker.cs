// Compiled only by -BuildOnly. Run only under a private offline test folder.
using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Web.Script.Serialization;

internal static class MockWorker {
    public static int Main(string[] args) {
        if(args.Length!=1 || args[0]!="--chatgpt-worker" ||
            !Path.GetFileName(Environment.CurrentDirectory).StartsWith("dock-fixture-",StringComparison.Ordinal))
            return 2;
        var json=new JavaScriptSerializer();
        Console.OutputEncoding=new UTF8Encoding(false);
        string raw=Console.In.ReadToEnd();
        var request=json.Deserialize<Dictionary<string,string>>(raw);
        string op=request["op"];
        const string slug="orchester-review-0123456789abcdef";
        const string path="collaborator.json";
        File.AppendAllText("requests.jsonl",raw+"\n");
        if(request.Count==1 && op=="list"){
            if(File.Exists("delayed"))System.Threading.Thread.Sleep(250);
            Console.Write(json.Serialize(new{collaborators=new object[]{
                new{id=new string('a',64),alias="offline",model="Offline",provider="Mock",keyConfigured=false},
                new{id="0123456789abcdef"+new string('b',48),model_id=slug,alias="review",
                    model="test-mini",display_name="审阅模型",role="校对",provider="Fixture",keyConfigured=true}
            }}));
        }else if(request.Count==2 && op=="set_collaborator" && request["model"]==slug){
            if(File.Exists("deny")){
                Console.Write("{\"error\":\"stale_selection\"}");
            }else{
                File.WriteAllText(path,json.Serialize(new{version=1,source="desktop",alias="review",model_id=slug}));
                Console.Write(json.Serialize(new{selected=true,source="desktop",alias="review",model_id=slug}));
            }
        }else if(request.Count==1 && op=="clear_collaborator"){
            File.Delete(path);
            Console.Write("{\"cleared\":true}");
        }else return 3;
        return 0;
    }
}

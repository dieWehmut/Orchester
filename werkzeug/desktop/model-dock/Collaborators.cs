// Only the installed desktop worker may access grants or save a preference.
// The dock never receives credentials, tasks or the surrounding conversation.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

internal sealed class ModelRow {
    public string Alias,ModelId,Label,Detail;
    public bool Available;
}

internal sealed class Choice {
    public int version {get;set;}
    public string source {get;set;}
    public string alias {get;set;}
    public string model_id {get;set;}

    internal static bool ValidAlias(string value) {
        return Regex.IsMatch(value??"", @"\A[A-Za-z0-9][A-Za-z0-9_.-]{0,63}\z");
    }
    internal bool Valid() {
        if(version!=1 || !ValidAlias(alias))return false;
        if(source=="standalone")return Regex.IsMatch(model_id??"", @"\A[a-f0-9]{64}\z");
        string prefix="orchester-"+alias+"-";
        return source=="desktop" && model_id!=null && model_id.StartsWith(prefix,StringComparison.Ordinal)
            && Regex.IsMatch(model_id.Substring(prefix.Length), @"\A[a-f0-9]{16}\z");
    }
    internal bool Matches(ModelRow row) {
        return row!=null && source=="desktop" && alias==row.Alias && model_id==row.ModelId;
    }
    internal bool Same(Choice other) {
        return other!=null && source==other.source && alias==other.alias && model_id==other.model_id;
    }
}

internal sealed class Grant {
    public string id {get;set;}
    public string model_id {get;set;}
    public string alias {get;set;}
    public string model {get;set;}
    public string provider {get;set;}
    public string display_name {get;set;}
    public string label {get;set;}
    public string role {get;set;}
    public string destination {get;set;}
    public bool keyConfigured {get;set;}
}
internal sealed class Reply {
    public Grant[] collaborators {get;set;}
    public bool selected {get;set;}
    public bool cleared {get;set;}
    public string source {get;set;}
    public string alias {get;set;}
    public string model_id {get;set;}
    public string error {get;set;}
}

internal sealed class Picker {
    private readonly string worker,preference,workDir;
    private static readonly UTF8Encoding Utf8=new UTF8Encoding(false,true);

    public Picker() : this(
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),"Orchester","orchester-desktop.exe"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),".orchester","collaborator.json"),null) {}
    internal Picker(string file,string saved,string cwd) {
        if(!Path.IsPathRooted(file)||!Path.IsPathRooted(saved))throw new InvalidDataException();
        worker=file;preference=saved;workDir=cwd??Path.GetDirectoryName(file);
    }

    public Choice ReadChoice() {
        try {
            if((File.GetAttributes(preference)&FileAttributes.ReparsePoint)!=0)throw new InvalidDataException();
            using(var input=new FileStream(preference,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete)){
                if(input.Length>2048)throw new InvalidDataException();
                var inputBytes=new byte[2049];
                int length=0,n;
                while(length<inputBytes.Length && (n=input.Read(inputBytes,length,inputBytes.Length-length))!=0)length+=n;
                if(length>=inputBytes.Length)throw new InvalidDataException();
                var json=new JavaScriptSerializer{MaxJsonLength=2048,RecursionLimit=6};
                string raw=Utf8.GetString(inputBytes,0,length).TrimStart('\uFEFF');
                var data=json.Deserialize<Dictionary<string,object>>(raw);
                if(data==null || data.Count!=4 || !data.ContainsKey("version") || !(data["version"] is int) ||
                    !data.ContainsKey("source") || !(data["source"] is string) ||
                    !data.ContainsKey("alias") || !(data["alias"] is string) ||
                    !data.ContainsKey("model_id") || !(data["model_id"] is string))
                    throw new InvalidDataException();
                var result=json.ConvertToType<Choice>(data);
                if(!result.Valid())throw new InvalidDataException();
                return result;
            }
        } catch(FileNotFoundException){return null;}
          catch(DirectoryNotFoundException){return null;}
    }

    private Reply Call(object payload) {
        var json=new JavaScriptSerializer{MaxJsonLength=262144,RecursionLimit=12};
        var info=new ProcessStartInfo(worker,"--chatgpt-worker");
        info.UseShellExecute=false;info.RedirectStandardInput=true;info.RedirectStandardOutput=true;
        info.StandardOutputEncoding=Utf8;
        info.CreateNoWindow=true;info.WorkingDirectory=workDir;
        info.EnvironmentVariables.Clear();
        foreach(var key in new[]{"APPDATA","LOCALAPPDATA","USERPROFILE","SystemRoot","TEMP","TMP"}){
            string value=Environment.GetEnvironmentVariable(key);
            if(!String.IsNullOrEmpty(value))info.EnvironmentVariables[key]=value;
        }
        using(var proc=Process.Start(info)){
            Task<string> output=proc.StandardOutput.ReadToEndAsync();
            var bytes=Utf8.GetBytes(json.Serialize(payload));
            proc.StandardInput.BaseStream.Write(bytes,0,bytes.Length);
            proc.StandardInput.Close();
            if(!proc.WaitForExit(8000)){proc.Kill();throw new TimeoutException();}
            if(proc.ExitCode!=0 || !output.Wait(500))throw new IOException();
            var reply=json.Deserialize<Reply>(output.Result);
            if(reply==null || reply.error!=null)throw new InvalidDataException();
            return reply;
        }
    }

    private static bool Safe(string value){
        return !String.IsNullOrWhiteSpace(value) && value.Length<=256 && !value.Any(Char.IsControl);
    }
    internal static List<ModelRow> Parse(Reply reply) {
        if(reply==null || reply.error!=null || reply.collaborators==null || reply.collaborators.Length>32)
            throw new InvalidDataException();
        var aliases=new HashSet<string>(StringComparer.Ordinal);
        var rows=new List<ModelRow>();
        foreach(var g in reply.collaborators){
            if(g==null || !Choice.ValidAlias(g.alias) || !aliases.Add(g.alias) ||
                !Regex.IsMatch(g.id??"", @"\A[a-f0-9]{64}\z") || !Safe(g.model))throw new InvalidDataException();
            // Older list responses carry only the complete grant digest.
            string slug="orchester-"+g.alias+"-"+g.id.Substring(0,16);
            if(g.model_id!=null && g.model_id!=slug)throw new InvalidDataException();
            string label=Safe(g.display_name)?g.display_name:Safe(g.label)?g.label:g.model;
            label=String.Join(" · ",label.Split(new[]{" · "},StringSplitOptions.RemoveEmptyEntries)
                .Select(part=>part.Trim()).Distinct(StringComparer.OrdinalIgnoreCase));
            string suffix=" · "+g.alias;
            if(label.EndsWith(suffix,StringComparison.OrdinalIgnoreCase))label=label.Substring(0,label.Length-suffix.Length);
            if(!Safe(label))label=g.alias;
            string detail=String.Join(" · ",new[]{g.alias,g.provider,g.model,g.role,g.destination}
                .Where(Safe).Distinct(StringComparer.OrdinalIgnoreCase));
            rows.Add(new ModelRow{Alias=g.alias,ModelId=slug,Label=label,Detail=detail,Available=g.keyConfigured});
        }
        foreach(var group in rows.GroupBy(row=>row.Label,StringComparer.OrdinalIgnoreCase).Where(group=>group.Count()>1)){
            foreach(var row in group)if(!String.Equals(row.Alias,row.Label,StringComparison.OrdinalIgnoreCase))
                row.Label+=" · "+row.Alias;
        }
        return rows;
    }
    public List<ModelRow> Models(){return Parse(Call(new{op="list"}));}

    public Choice Save(ModelRow row) {
        if(row==null){
            if(!Call(new{op="clear_collaborator"}).cleared || ReadChoice()!=null)throw new InvalidDataException();
            return null;
        }
        var expected=new Choice{version=1,source="desktop",alias=row.Alias,model_id=row.ModelId};
        if(!row.Available || !expected.Valid())throw new InvalidDataException();
        var receipt=Call(new{op="set_collaborator",model=row.ModelId});
        if(!receipt.selected || receipt.source!="desktop" || receipt.alias!=row.Alias || receipt.model_id!=row.ModelId)
            throw new InvalidDataException();
        var saved=ReadChoice();
        if(!expected.Same(saved))throw new InvalidDataException();
        return saved;
    }
}

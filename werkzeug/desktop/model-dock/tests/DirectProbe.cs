// Run against an isolated CODEX_HOME and a synthetic thread only.
using System;
class DirectProbe {
    static void Main(string[] args){try{Run(args);}catch(Exception ex){var e=ex.GetBaseException();Console.WriteLine("FAIL "+e.GetType()+" "+e.Message+" "+e.StackTrace);Environment.ExitCode=1;}}
    static void Run(string[] args){
        if(Environment.GetEnvironmentVariable("CODEX_HOME")==null)throw new Exception();
        var history=Direct.History(args[0]);
        if(!history.Contains("FIRST42"))throw new Exception("history");
        Direct.Sync(args[0],new[]{Direct.Message(true,"NEXT43"),Direct.Message(false,"中文 CHILD_OK")});
        if(!Direct.History(args[0]).Contains("中文 CHILD_OK"))throw new Exception("sync");
        Console.WriteLine("History and UTF8 sync passed");
    }
}
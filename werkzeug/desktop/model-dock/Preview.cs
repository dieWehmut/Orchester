using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Rectangle = System.Drawing.Rectangle;

internal static class Preview {
    private static List<ModelRow> Samples(){
        string[] names={"DeepSeek Flash","Kimi K2.5","Gemini Pro","Claude Sonnet","Qwen Coder"};
        string[] aliases={"deepseek","Kimi-K2.5","gemini","sonnet","qwen"};
        return Picker.Parse(new Reply{collaborators=names.Select((name,i)=>new Grant{
            id=new string((char)('a'+i),64),alias=aliases[i],model=name,provider="示例服务",
            role="只读审阅",keyConfigured=i!=4}).ToArray()});
    }
    public static void Save(string file,string[] options) {
        bool dark=options.Contains("dark");
        var models=Samples();
        var choice=new Choice{version=1,source="desktop",alias=models[1].Alias,model_id=models[1].ModelId};
        if(options.Contains("standalone"))choice=new Choice{version=1,source="standalone",alias="local-review",model_id=new string('c',64)};
        if(options.Contains("empty"))models.Clear();
        if(options.Contains("clear"))choice=null;
        var view=new SelectionView(dark);
        var button=view.Trigger(delegate{});
        view.ShowChoice(choice);
        view.Build(models,choice,delegate{},false,10,
            options.Contains("standalone")?"独立配置 · local-review":null);
        if(options.Contains("hover") && models.Count>0)view.Highlight(0,false);
        var stage=new Canvas{Width=view.Frame.Width+32,Height=view.Frame.Height+80,
            Background=dark?new SolidColorBrush(Color.FromRgb(24,24,24)):Brushes.White};
        stage.Children.Add(view.Frame);
        Canvas.SetLeft(view.Frame,16);Canvas.SetTop(view.Frame,4);
        stage.Children.Add(button);
        Canvas.SetLeft(button,stage.Width-SelectionView.Shadow-16-button.Width);
        Canvas.SetTop(button,4+view.Frame.Height-SelectionView.Shadow+8);
        var size=new Size(stage.Width,stage.Height);
        stage.Measure(size);stage.Arrange(new Rect(size));stage.UpdateLayout();
        var target=new RenderTargetBitmap((int)size.Width,(int)size.Height,96,96,PixelFormats.Pbgra32);
        target.Render(stage);
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(target));
        using(var output=File.Create(file))encoder.Save(output);
    }
    private static void Require(bool condition,string message){
        if(!condition)throw new Exception(message);
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd,out Rectangle box);
    public static void Test(string file) {
        var lines=new List<string>();
        foreach(int h in new[]{28,32,40,50,60,80}){
            var a=new Anchor{Button=new Rectangle(1360,1270,4*h,h),Popup=new Rectangle(1160,510,358,450)};
            var area=new Rectangle(0,0,2400,1500);
            var normal=Dock.Position(a,area,false,127);
            var side=Dock.Position(a,area,true,127);
            Require(a.Button.Top==a.ChipBounds.Top && a.Button.Height==a.ChipBounds.Height,"button mismatch");
            normal.Inflate(-a.Pixels(SelectionView.Shadow),-a.Pixels(SelectionView.Shadow));
            Require(a.ChipBounds.Right<a.Button.Left && !a.Button.IntersectsWith(normal),"overlap");
            Require(side.Right-a.Pixels(SelectionView.Shadow)<a.Popup.Left,"popup overlap");
            Require(Dock.Position(a,new Rectangle(1080,0,540,1490),true,127).IsEmpty,"narrow screen");
            lines.Add("Matched "+h+" px, custom width "+a.ChipBounds.Width);
        }
        var rows=Enumerable.Range(0,18).Select(i=>new ModelRow{Label="Model "+i,Alias="test"+i,
            ModelId="orchester-test"+i+"-aaaaaaaaaaaaaaaa",Available=i!=0}).ToList();
        #if DOCK_TESTS
        var panel=new ThreadChat();
        panel.Open(rows,rows[1]);panel.Open(rows,rows[2]);
        Require(panel.IsVisible,"direct window");
        panel.Hide();
        lines.Add("Direct window model switching passed");
        #endif
        var view=new SelectionView(false);
        bool clicked=false;
        var trigger=view.Trigger(delegate{clicked=true;});
        trigger.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        Require(clicked && trigger.Height==40 && view.TriggerLabel=="模型续聊","trigger");
        view.Build(rows,null,delegate{},false,10,null);
        Require(view.Height==447,"scroll boundary");
        view.Build(rows.Take(2).ToList(),null,delegate{},false,10,null);
        Require(view.Height==127,"rebuild");
        var same=Picker.Parse(new Reply{collaborators=new[]{
            new Grant{id=new string('a',64),alias="test",model="Test · test",keyConfigured=true},
            new Grant{id=new string('b',64),alias="review",model="Test",keyConfigured=true}
        }});
        Require(same[0].Label=="Test" && same[1].Label=="Test · review","duplicate label");
        var original=new Choice{version=1,source="desktop",alias="test",model_id=same[0].ModelId};
        var reused=new Choice{version=1,source="desktop",alias="test",model_id="orchester-test-ffffffffffffffff"};
        var manual=new Choice{version=1,source="standalone",alias="test",model_id=new string('a',64)};
        foreach(var item in new[]{original,reused,manual}){
            view.Build(same,item,delegate{},false,10,null);
            Require(view.Marked==(item==original?same[0].ModelId:null),"selection crossed identities");
        }
        Require(!new Choice{version=1,source="desktop",alias="other",model_id=original.model_id}.Valid(),"slug mismatch");
        Require(!new Choice{version=1,source="standalone",alias="other",model_id=original.model_id}.Valid(),"source mismatch");
        view.ShowChoice(new Choice{alias=new string('W',64)});
        Require(trigger.Width<=SelectionView.TriggerMax,"long chip");
        view.ShowChoice(null);
        lines.Add("Trigger, scrolling, placement, identity checks and label deduplication passed");
#if DOCK_TESTS
        CheckWorker(file,view,lines);
#endif
        var window=new Surface(true){Opacity=0};
        foreach(int height in new[]{40,63,32}){
            var box=new Rectangle(123,137,(int)Math.Round(trigger.Width*height/40),height);
            window.Present(trigger,box,false);
            window.UpdateLayout();
            Rectangle r;
            Require(GetWindowRect(window.Hwnd,out r),"no live bounds");
            var actual=Rectangle.FromLTRB(r.X,r.Y,r.Width,r.Height);
            lines.Add("Native expected "+box+" measured "+actual);
            File.WriteAllLines(file,lines);
            Require(actual==box && Math.Abs(trigger.ActualWidth-trigger.Width)<1,"live button size mismatch");
        }
        window.Hide();
        lines.Add("Native surface matched all zoom levels");
        File.WriteAllLines(file,lines);
    }
#if DOCK_TESTS
    private static void CheckWorker(string file,SelectionView view,List<string> lines){
        string fixture=Path.Combine(Path.GetDirectoryName(Path.GetFullPath(file)),"dock-fixture-"+Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(fixture);
        string pref=Path.Combine(fixture,"collaborator.json");
        string worker=Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"Orchester.ModelDock.MockWorker.exe");
        var picker=new Picker(worker,pref,fixture);
        Require(picker.ReadChoice()==null,"unexpected preference");
        var items=picker.Models();
        Require(items.Count==2 && items[1].Label=="审阅模型" && !items[0].Available,"invalid fixture inventory");
        Choice saved=null;
        Action<ModelRow> save=row=>{saved=picker.Save(row);};
        view.Build(items,null,save,false,10,null);
        view.Navigate(Key.Home,false);
        Require(view.Cursor==1,"did not skip disabled option");
        view.Navigate(Key.Enter,false);
        Require(saved!=null && saved.Matches(items[1]),"set or receipt");
        view.ShowChoice(picker.ReadChoice());
        view.Build(items,saved,save,false,10,null);
        Require(view.TriggerLabel=="review" && view.Marked==saved.model_id,"selection not visible");
        string log=Path.Combine(fixture,"requests.jsonl");
        File.WriteAllText(pref,new JavaScriptSerializer().Serialize(new{version=1,source="standalone",
            alias="review",model_id=new string('d',64)}));
        var external=picker.ReadChoice();
        view.ShowChoice(external);
        view.Build(items,external,save,false,10,null);
        Require(view.Marked==null && view.Reset!=null,"external choice highlighted a desktop grant");
        Require(File.ReadAllLines(log).Length==2,"preference polling launched a worker");
        view.Navigate(Key.End,false);
        view.Navigate(Key.Space,false);
        Require(saved==null && picker.ReadChoice()==null,"clear");
        view.ShowChoice(null);
        view.Build(items,null,save,true,10,null);
        view.Navigate(Key.Down,false);view.Navigate(Key.Enter,false);
        Require(view.TriggerLabel=="模型续聊" && view.Reset==null && File.ReadAllLines(log).Length==3,"busy or reset");
        File.WriteAllText(Path.Combine(fixture,"deny"),"");
        bool blocked=false;
        try{picker.Save(items[1]);}catch(InvalidDataException){blocked=true;}
        Require(blocked && picker.ReadChoice()==null,"rejected grant");
        string[] ops=File.ReadAllLines(log).Select(line=>new JavaScriptSerializer()
            .Deserialize<Dictionary<string,string>>(line)["op"]).ToArray();
        Require(String.Join(",",ops)=="list,set_collaborator,clear_collaborator,set_collaborator","unexpected operation");
        lines.Add("Mock worker pipe, set, external change, clear, rejection and keyboard checks passed");
        Dock.CheckPolling(picker,fixture);
        lines.Add("Closed-menu polling, three-second interval, UI responsiveness and stale result suppression passed");
    }
#endif
}

#if DOCK_TESTS
internal sealed partial class Dock {
    private static async Task Drain(Dock dock) {
        var end=DateTime.UtcNow.AddSeconds(10);
        while(dock.readingChoice || dock.readingList){
            if(DateTime.UtcNow>end)throw new TimeoutException("background refresh");
            await Task.Delay(15);
        }
    }
    internal static void CheckPolling(Picker source,string fixture) {
        var frame=new DispatcherFrame();
        Exception failure=null;
        Dispatcher.CurrentDispatcher.BeginInvoke(new Action(async delegate{
            try{
                var dock=new Dock(source,false);
                string path=Path.Combine(fixture,"collaborator.json");
                string log=Path.Combine(fixture,"requests.jsonl");
                int original=File.ReadAllLines(log).Length;
                File.WriteAllText(path,new JavaScriptSerializer().Serialize(new{version=1,source="standalone",
                    alias="local",model_id=new string('b',64)}));
                dock.Poll(DateTime.UtcNow);
                await Drain(dock);
                if(dock.view.TriggerLabel!="local" || RefreshInterval.TotalSeconds!=3)
                    throw new Exception("closed-menu choice");
                File.Delete(path);
                dock.Poll(dock.nextChoice.AddMilliseconds(-1));
                if(dock.readingChoice)throw new Exception("early preference read");
                dock.Poll(dock.nextChoice);
                await Drain(dock);
                if(dock.view.TriggerLabel!=SelectionView.Title || File.ReadAllLines(log).Length!=original)
                    throw new Exception("closed-menu worker call");
                File.WriteAllText(Path.Combine(fixture,"delayed"),"");
                dock.expanded=true;
                dock.Poll(DateTime.UtcNow);
                dock.Poll(DateTime.UtcNow);
                await Task.Delay(25);
                if(!dock.readingList)throw new Exception("blocked dispatcher");
                dock.revision++;
                await Drain(dock);
                if(dock.models.Count!=0 || File.ReadAllLines(log).Length!=original+1)
                    throw new Exception("concurrent list or stale result");
                dock.Poll(DateTime.UtcNow);
                await Drain(dock);
                if(dock.models.Count!=2 || File.ReadAllLines(log).Length!=original+2)
                    throw new Exception("missing refreshed grants");
            } catch(Exception error){failure=error;}
            finally {frame.Continue=false;}
        }));
        Dispatcher.PushFrame(frame);
        if(failure!=null)throw failure;
    }
}
#endif

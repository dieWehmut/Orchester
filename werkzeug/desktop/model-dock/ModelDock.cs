// Per-user companion for the Windows ChatGPT client. No window injection,
// key hooks, account credentials or inference proxy.
using System;

using System.Text;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Media.Animation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using System.Linq;
using Rectangle = System.Drawing.Rectangle;
using Screen = System.Windows.Forms.Screen;
using System.Windows.Automation;
using System.Threading;
using System.Threading.Tasks;
using System.Diagnostics;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.IO;
using System.Web.Script.Serialization;
using Microsoft.Win32;

internal sealed class Anchor {
    public Rectangle Button,Host,Popup;
    public int ChipWidth=SelectionView.TriggerMin;
    public IntPtr Window;
    public float Zoom { get { return Button.Height / 40f; } }
    public int Pixels(double u){ return (int)Math.Round(Zoom*u); }
    public bool Menu {get{return !Popup.IsEmpty;}}
    public Rectangle ChipBounds {
        get { return new Rectangle(Button.Left-Pixels(ChipWidth+4),Button.Top,Pixels(ChipWidth),Button.Height); }
    }
    // UI Automation reports physical pixels, including the Electron zoom. The
    // Win32 DPI alone is not a measure of the density of the web composer.
    internal static Anchor Find(IntPtr hwnd) {
        var root=AutomationElement.FromHandle(hwnd);
        var bounds=root.Current.BoundingRectangle;
        var button=new PropertyCondition(AutomationElement.ControlTypeProperty,ControlType.Button);
        var anchor=new Anchor{Window=hwnd,Host=Physical(bounds)};
        foreach(AutomationElement item in root.FindAll(TreeScope.Descendants,button)){
            try {
                var b=item.Current.BoundingRectangle;
                if(b.IsEmpty || b.Width<40 || b.Height<15 || b.Height>128 || b.Width>18*b.Height ||
                   b.Bottom<bounds.Top+bounds.Height*.45 || b.Bottom>bounds.Bottom+2)continue;
                var name=item.Current.Name??"";
                if(name.Length>110 || !Regex.IsMatch(name,@"^(GPT[- ][\d]|选择模型$|切换模型$|Select model$|Choose model$|Change model$)",RegexOptions.IgnoreCase))continue;
                if (item.Current.IsOffscreen || b.Bottom<=anchor.Button.Bottom)continue;
                var parent=TreeWalker.ControlViewWalker.GetParent(item);
                if(parent!=null && (parent.Current.ControlType==ControlType.Menu ||
                   parent.Current.ControlType==ControlType.MenuItem || parent.Current.ControlType==ControlType.List))continue;
                anchor.Button=Physical(b);
            }catch(ElementNotAvailableException){}
        }
        if(anchor.Button.IsEmpty)return null;
        var header=new OrCondition(new PropertyCondition(AutomationElement.NameProperty,"选择模型"),
            new PropertyCondition(AutomationElement.NameProperty,"Select model"),
            new PropertyCondition(AutomationElement.NameProperty,"Choose model"),
            new PropertyCondition(AutomationElement.NameProperty,"推荐模型集"));
        foreach(AutomationElement e in root.FindAll(TreeScope.Descendants,header)){
            try{
                var b=e.Current.BoundingRectangle;
                if(b.IsEmpty || b.Width<=0 || b.Height<=0 || e.Current.IsOffscreen ||
                   b.Bottom>anchor.Button.Top || b.Bottom<anchor.Button.Top-anchor.Pixels(720) ||
                   Math.Abs(b.Right-anchor.Button.Right)>anchor.Pixels(590)) continue;
                // Use the host's actual popup edges when exposed. Its text is
                // inset, so the label itself is not a placement rectangle.
                var parent=e;
                for(int n=0;n<6 && parent!=null;n++){
                    var box=parent.Current.BoundingRectangle;
                    if(!box.IsEmpty && box.Width>=anchor.Pixels(235) && box.Width<=anchor.Pixels(530)
                       && box.Height>=anchor.Pixels(88) && box.Bottom<=anchor.Button.Top+anchor.Pixels(5)){
                        anchor.Popup=Physical(box);
                        if(box.Height>anchor.Pixels(180))return anchor;
                    }
                    parent=TreeWalker.ControlViewWalker.GetParent(parent);
                }
                if(anchor.Popup.IsEmpty)anchor.Popup=new Rectangle((int)b.Left-anchor.Pixels(19),
                     (int)b.Top-anchor.Pixels(10),anchor.Pixels(358),anchor.Pixels(450));
                break;
            }catch(ElementNotAvailableException){}
        }
        return anchor;
    }
    private static Rectangle Physical(Rect r){
        return Rectangle.FromLTRB((int)Math.Round(r.Left),(int)Math.Round(r.Top),(int)Math.Round(r.Right),(int)Math.Round(r.Bottom));
    }
}

internal static class Native {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h,int index);
    [DllImport("user32.dll")] public static extern int SetWindowLong(IntPtr h,int index,int value);
    private static readonly string owner=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),"WindowsApps","OpenAI.Codex_");
    public static bool Official(IntPtr hwnd) {
        if(hwnd==IntPtr.Zero||IsIconic(hwnd))return false;
        uint pid;GetWindowThreadProcessId(hwnd,out pid);
        try{using(var proc=Process.GetProcessById((int)pid)){
            if(!String.Equals(proc.ProcessName,"ChatGPT",StringComparison.OrdinalIgnoreCase) &&
                !String.Equals(proc.ProcessName,"Codex",StringComparison.OrdinalIgnoreCase))return false;
            var path=proc.MainModule.FileName;
            return path.StartsWith(owner,StringComparison.OrdinalIgnoreCase)&&
                (path.EndsWith(@"\app\ChatGPT.exe",StringComparison.OrdinalIgnoreCase)||
                 path.EndsWith(@"\app\Codex.exe",StringComparison.OrdinalIgnoreCase));
        }}catch{return false;}
    }
}
internal sealed class Surface : Window {
    public IntPtr Hwnd {get;private set;}
    public Surface(bool chip) {
        WindowStyle=WindowStyle.None;ResizeMode=ResizeMode.NoResize;
        AllowsTransparency=true;Background=Brushes.Transparent;
        ShowInTaskbar=false;Topmost=true;ShowActivated=false;
        SizeToContent=SizeToContent.Manual; WindowStartupLocation=WindowStartupLocation.Manual;
        Hwnd=new WindowInteropHelper(this).EnsureHandle();
        // Tool windows stay out of Alt+Tab. Clicking the chip never takes
        // keyboard focus away from the editor.
        Native.SetWindowLong(Hwnd,-20,Native.GetWindowLong(Hwnd,-20)|0x80|(chip?0x08000000:0));
        Closing+=(s,e)=>{e.Cancel=true;Hide();};
    }
    public void Present(FrameworkElement body,Rectangle bounds,bool activate){
        bool entering=!IsVisible;
        var dpi=HwndSource.FromHwnd(Hwnd).CompositionTarget.TransformToDevice;
        var w=bounds.Width/dpi.M11;
        var h=bounds.Height/dpi.M22;
        if(Content!=body || Width!=w || Height!=h){
            body.LayoutTransform=new ScaleTransform(w/body.Width,h/body.Height);
            Width=w;Height=h;Content=body;
        }
        Native.SetWindowPos(Hwnd,new IntPtr(-1),bounds.Left,bounds.Top,bounds.Width,bounds.Height,0x0010);
        if(entering){
            Show();
            if(activate)Activate();
            if(activate && SystemParameters.ClientAreaAnimation)
                body.BeginAnimation(UIElement.OpacityProperty,new DoubleAnimation(0.25,1,TimeSpan.FromMilliseconds(105)){FillBehavior=FillBehavior.Stop});
        }
    }
}

internal sealed partial class Dock {
    private readonly Surface chip=new Surface(true), menu=new Surface(false);
    private readonly DispatcherTimer timer=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(125)};
    private List<ModelRow> models=new List<ModelRow>();
    private readonly Picker picker;
    private readonly bool followTheme;
    private static readonly TimeSpan RefreshInterval=TimeSpan.FromSeconds(3);
    private DateTime lastLook=DateTime.MinValue,nextChoice=DateTime.MinValue,nextList=DateTime.MinValue;
    private bool readingChoice,readingList,locating,expanded,automatic,working;
    private int revision;
    private Choice choice;
    private string notice;
    private Anchor anchor;
    private SelectionView view;
    private Button trigger;
    private string fingerprint;
    private int visible;
    public Dock():this(new Picker(),true){}
    private Dock(Picker source,bool live){
        picker=source;followTheme=live;
        Colors(false);
        menu.PreviewKeyDown+=(s,e)=>{
            if(e.Key==Key.Escape){e.Handled=true;Collapse(true);}
            else e.Handled=view.Navigate(e.Key,Keyboard.Modifiers==ModifierKeys.Shift);
        };
        menu.Deactivated+=delegate{
            if(!automatic && !chip.IsMouseOver && !working)Collapse(false);
        };
        menu.PreviewMouseDown+=(s,e)=>{
            if(automatic && !working)automatic=false;
        };
        if(live){timer.Tick+=Tick;timer.Start();}
    }
    private static bool Dark(){
        return Convert.ToInt32(Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize","AppsUseLightTheme",1))==0;
    }
    private void Colors(bool dark){
        if(view!=null && view.Dark==dark)return;
        view=new SelectionView(dark);
        trigger=view.Trigger(delegate{if(expanded)Collapse(true);else Open(false);});
        view.ShowChoice(choice);
        visible=0;
    }
    private void Collapse(bool restore){
        bool focus=restore && Native.GetForegroundWindow()==menu.Hwnd && anchor!=null;
        expanded=false;automatic=false;menu.Hide();view.Active(false);
        if(focus && Native.Official(anchor.Window))Native.SetForegroundWindow(anchor.Window);
    }
    private void Off(){Collapse(false);chip.Hide();anchor=null;}
    private bool Live(IntPtr fg,IntPtr host){
        return fg==host || (anchor!=null && anchor.Window==host && (fg==chip.Hwnd || fg==menu.Hwnd));
    }
    private void Poll(DateTime now){
        if(working)return;
        if(!readingChoice && now>=nextChoice)RefreshChoice();
        if(expanded && !readingList && now>=nextList)RefreshList();
    }
    private async void Tick(object sender,EventArgs e) {
        var fg=Native.GetForegroundWindow();
        bool own=fg==chip.Hwnd || fg==menu.Hwnd;
        var host=own && anchor!=null ? anchor.Window:fg;
        if(!Native.Official(host)){Off();return;}
        if(anchor!=null && anchor.Window!=host)Off();
        var now=DateTime.UtcNow;
        Poll(now);
        if(locating || (now-lastLook).TotalMilliseconds<335 || !Live(Native.GetForegroundWindow(),host))return;
        locating=true;lastLook=now;
        try{
            Anchor spot=await Task.Run(()=>Anchor.Find(host));
            if(!Live(Native.GetForegroundWindow(),host))return;
            if(spot==null){Off();return;}
            spot.ChipWidth=(int)trigger.Width;
            if(spot.ChipBounds.Left<spot.Host.Left+spot.Pixels(12)){Off();return;}
            bool wasOpen=anchor!=null && anchor.Menu;
            bool changed=anchor==null || spot.Button!=anchor.Button || spot.Popup!=anchor.Popup ||
                spot.ChipWidth!=anchor.ChipWidth;
            anchor=spot;
            if(changed || !chip.IsVisible || chip.Content!=trigger)chip.Present(trigger,spot.ChipBounds,false);
            if(spot.Menu && !wasOpen && !expanded && !working)Open(true);
            else if(!spot.Menu && automatic)Collapse(false);
            else if(expanded && (changed || visible==0))Place(false);
        }catch{Off();}finally{locating=false;}
    }
    // A closed menu never launches the desktop worker. Poll the small shared
    // preference off the UI thread so plugin-side choices are reflected here.
    private async void RefreshChoice(){
        readingChoice=true;
        int started=revision;
        try {
            var result=await Task.Run(()=>Tuple.Create(followTheme && Dark(),picker.ReadChoice()));
            if(started!=revision || working)return;
            Colors(result.Item1);
            ApplyChoice(result.Item2);
        } catch {
            if(started==revision && !working)ApplyChoice(null);
        } finally {
            readingChoice=false;
            nextChoice=started==revision?DateTime.UtcNow+RefreshInterval:DateTime.MinValue;
        }
    }
    private void ApplyChoice(Choice next){
        if(choice==null?next==null:choice.Same(next))return;
        choice=next;
        view.ShowChoice(choice);
        visible=0;
        // Position is updated by the regular anchor pass, without activating
        // another window or briefly drawing a button over the native control.
    }
    private async void RefreshList(){
        readingList=true;
        int started=revision;
        string failure=null;
        List<ModelRow> next;
        try { next=await Task.Run(()=>picker.Models()); }
        catch { next=new List<ModelRow>();failure="无法读取授权，请检查桌面端"; }
        finally { readingList=false; }
        if(!expanded || working || started!=revision)return;
        nextList=DateTime.UtcNow+RefreshInterval;
        string id=new JavaScriptSerializer().Serialize(next);
        if(id==fingerprint && failure==notice)return;
        fingerprint=id;models=next;notice=failure;visible=0;
        Place(false);
    }
    private void Open(bool fromHost){
        if(anchor==null || working)return;
        automatic=fromHost;expanded=true;visible=0;revision++;
        models=new List<ModelRow>();fingerprint=null;notice="正在读取授权…";
        nextList=DateTime.MinValue;nextChoice=DateTime.MinValue;
        Place(!fromHost);
        if(expanded && !readingList)RefreshList();
        if(!readingChoice)RefreshChoice();
    }
    // Keep the native popup completely unobstructed. On a narrow display the
    // user can still open the standalone custom menu from the composer.
    internal static Rectangle Position(Anchor spot,Rectangle area,bool side,int height){
        const int pad=SelectionView.Shadow;
        int margin=spot.Pixels(6), w=spot.Pixels(SelectionView.Width), h=spot.Pixels(height);
        if(area.Width<w+margin*2 || area.Height<h+margin*2)return Rectangle.Empty;
        int x=spot.ChipBounds.Right-w, y=spot.Button.Top-h-spot.Pixels(8);
        if(side){
            x=spot.Popup.Left-w-spot.Pixels(8);y=spot.Popup.Top;
            if(x<area.Left+margin)x=spot.Popup.Right+spot.Pixels(8);
            if(x+w>area.Right-margin)return Rectangle.Empty;
        }else if(y<area.Top+margin && spot.Button.Bottom+h+margin<area.Bottom){
            y=spot.Button.Bottom+spot.Pixels(8);
        }
        x=Math.Max(area.Left+margin,Math.Min(x,area.Right-margin-w));
        y=Math.Max(area.Top+margin,Math.Min(y,area.Bottom-margin-h));
        return new Rectangle(x-spot.Pixels(pad),y-spot.Pixels(pad),spot.Pixels(SelectionView.Width+2*pad),spot.Pixels(height+2*pad));
    }
    private void Place(bool activate){
        if(anchor==null || !expanded)return;
        var area=Screen.FromRectangle(anchor.Button).WorkingArea;
        int maxRows=Math.Max(1,Math.Min(10,(int)((area.Height/anchor.Zoom-76)/SelectionView.Row)));
        if(visible!=maxRows){
            visible=maxRows;
            string status=notice;
            if(String.IsNullOrEmpty(status) && choice!=null && models.Count>0){
                if(choice.source=="standalone")status="独立配置 · "+choice.alias;
                else if(!models.Any(choice.Matches))status="已选授权发生变化";
            }
            view.Build(models,choice,Choose,working,visible,status);
        }
        var rect=Position(anchor,area,automatic || anchor.Menu,view.Height);
        if(rect.IsEmpty){Collapse(false);return;}
        view.Active(!automatic);
        menu.Present(view.Frame,rect,activate);
    }
    ThreadChat chat;
    private async void Choose(ModelRow row){
        if(working || !expanded || (row==null?choice==null:!row.Available || !models.Contains(row)))return;
        if(row!=null && (Keyboard.Modifiers & ModifierKeys.Shift)==0){
            var list=models;
            Collapse(false);
            if(chat==null)chat=new ThreadChat();
            chat.Open(list,row);
            return;
        }
        revision++;working=true;visible=0;Place(false);
        try{
            var saved=await Task.Run(()=>picker.Save(row));
            ApplyChoice(saved);
            Collapse(true);
        }catch{
            if(expanded)notice="保存失败，请核对授权";
        }finally{
            working=false;
            nextChoice=DateTime.MinValue;
            nextList=DateTime.UtcNow+RefreshInterval;
            if(expanded){visible=0;Place(false);}
        }
    }
    private static void ExitWhenParentExits(int parentPid){
        try{
            using(var parent=Process.GetProcessById(parentPid)){
                if(parent.Id==Process.GetCurrentProcess().Id)return;
                parent.WaitForExit();
            }
        }catch(ArgumentException){
        }catch(InvalidOperationException){
        }catch(System.ComponentModel.Win32Exception){
        }
        Environment.Exit(0);
    }
    [STAThread] static void Main(string[] args){
        // The native provider adapter already extends the real model list.
        // Do not mount a second picker or launch the legacy chat window.
        if ((args.Length==0 || args[0]=="--parent-pid") &&
            File.Exists(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"NativeProvider","Orchester.Cli.exe"))) return;
        Native.SetProcessDpiAwarenessContext(new IntPtr(-4));
        var app=new Application{ShutdownMode=ShutdownMode.OnExplicitShutdown};
        if(args.Length==2 && args[0]=="--inspect"){
            var lines=new List<string>();
            foreach(var p in Process.GetProcessesByName("ChatGPT")){
                if(!Native.Official(p.MainWindowHandle))continue;
                var spot=Anchor.Find(p.MainWindowHandle);
                if(spot==null){lines.Add("No model control");continue;}
                lines.Add("Model anchor "+spot.Button);
                lines.Add("Custom control "+spot.ChipBounds);
                lines.Add("Menu width "+spot.Pixels(SelectionView.Width)+" row "+spot.Pixels(SelectionView.Row));
            }
            lines.Add("Authorized collaborators "+new Picker().Models().Count);
            File.WriteAllLines(args[1],lines);
            return;
        }
        if(args.Length>=2 && args[0]=="--preview"){
            Preview.Save(args[1],args.Skip(2).ToArray());
            return;
        }
        if(args.Length==2 && args[0]=="--test"){
            try{Preview.Test(args[1]);}
            catch(Exception e){File.WriteAllText(args[1],"Offline checks failed: "+e);Environment.ExitCode=1;}
            return;
        }
        int parentPid=0;
        for(int i=0;i+1<args.Length;i++){
            if(args[i]=="--parent-pid"){
                int parsedPid;
                if(int.TryParse(args[i+1],out parsedPid) && parsedPid>0)parentPid=parsedPid;
            }
        }
        bool start;
        using(var instance=new System.Threading.Mutex(true,@"Local\Orchester.ChatGPT.ModelDock.v1",out start)){
            if(!start)return;
            if(parentPid>0){
                var watcher=new Thread(delegate(){ExitWhenParentExits(parentPid);});
                watcher.IsBackground=true;
                watcher.Start();
            }
            var dock=new Dock();app.Run();GC.KeepAlive(dock);
        }
    }
}

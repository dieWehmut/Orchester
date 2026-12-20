using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

// Keep the original composer's 40-pixel design scale. Surface compensates for
// monitor DPI and app zoom once, including all text, symbols and hit targets.
internal sealed class SelectionView {
    public const int Shadow=22, Width=358, Inset=7, Heading=40, Row=40, TriggerMin=104, TriggerMax=184;
    public const string Title="模型续聊";
    private readonly SolidColorBrush ink,muted,paper,edge,hover;
    private static readonly SolidColorBrush Hit=ColorBrush(1,0,0,0);
    private static readonly FontFamily Face=new FontFamily("Segoe UI, Microsoft YaHei UI");
    private static readonly ControlTemplate Chrome=(ControlTemplate)System.Windows.Markup.XamlReader.Parse(
        "<ControlTemplate xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" TargetType=\"Button\">"+
        "<Border Background=\"{TemplateBinding Background}\" CornerRadius=\"15\">"+
        "<ContentPresenter VerticalAlignment=\"Center\" HorizontalAlignment=\"Stretch\"/></Border></ControlTemplate>");
    private readonly List<Button> rows=new List<Button>();
    private int cursor=-1;
    private ScrollViewer scroll;
    private Border thumb;
    private Button trigger;
    private TextBlock heading,triggerText;
    public int Height {get;private set;}
    public Border Frame {get;private set;}
    public bool Dark {get;private set;}
    internal Button Reset {get;private set;}
    internal string Marked {get;private set;}
    internal string TriggerLabel {get{return triggerText.Text;}}
    internal int Cursor {get{return cursor;}}

    public SelectionView(bool dark){
        Dark=dark;
        ink=dark?ColorBrush(255,239,239,240):ColorBrush(255,26,28,31);
        muted=dark?ColorBrush(255,177,178,180):ColorBrush(255,108,109,112);
        paper=dark?ColorBrush(255,39,39,40):Brushes.White;
        edge=dark?ColorBrush(255,68,68,70):ColorBrush(255,225,225,226);
        hover=dark?ColorBrush(255,60,60,63):ColorBrush(255,241,241,242);
    }
    private static SolidColorBrush ColorBrush(byte a,byte r,byte g,byte b){
        var brush=new SolidColorBrush(Color.FromArgb(a,r,g,b));brush.Freeze();return brush;
    }
    private TextBlock Label(string text,Brush color,double size,int indent){
        var label=new TextBlock{Text=text,FontFamily=Face,FontSize=size,FontWeight=FontWeights.Normal,
            Foreground=color,VerticalAlignment=VerticalAlignment.Center,TextTrimming=TextTrimming.CharacterEllipsis,
            TextWrapping=TextWrapping.NoWrap,Margin=new Thickness(indent,0,indent,0)};
        TextOptions.SetTextRenderingMode(label,TextRenderingMode.Grayscale);
        TextOptions.SetTextFormattingMode(label,TextFormattingMode.Ideal);
        return label;
    }
    private System.Windows.Shapes.Path Icon(string path,Brush color){
        return new System.Windows.Shapes.Path{Data=Geometry.Parse(path),Stroke=color,StrokeThickness=1.8,
            StrokeStartLineCap=PenLineCap.Round,StrokeEndLineCap=PenLineCap.Round,
            StrokeLineJoin=PenLineJoin.Round,VerticalAlignment=VerticalAlignment.Center,
            Margin=new Thickness(3,0,11,0),SnapsToDevicePixels=false};
    }
    private Button Item(string text,bool enabled,Action select,string hint){
        var button=new Button{Template=Chrome,Height=Row,Padding=new Thickness(0),FocusVisualStyle=null,
            Background=Hit,IsEnabled=enabled,Cursor=enabled?Cursors.Hand:Cursors.Arrow,
            Content=Label(text,enabled?ink:muted,17.5,12),ToolTip=hint};
        AutomationProperties.SetName(button,text);AutomationProperties.SetHelpText(button,hint);
        ToolTipService.SetInitialShowDelay(button,600);ToolTipService.SetShowOnDisabled(button,true);
        button.Click+=delegate{if(button.IsEnabled)select();};
        return button;
    }
    public Button Trigger(Action toggle){
        trigger=Item(Title,true,toggle,"");
        trigger.Focusable=false;
        triggerText=(TextBlock)trigger.Content;trigger.Content=null;
        triggerText.Margin=new Thickness(9,0,2,0);
        triggerText.TextAlignment=TextAlignment.Center;
        var body=new DockPanel();
        var arrow=Icon("M 1,1 L 5,5 L 9,1",muted);
        DockPanel.SetDock(arrow,System.Windows.Controls.Dock.Right);
        body.Children.Add(arrow);body.Children.Add(triggerText);
        trigger.Content=body;
        trigger.MouseEnter+=delegate{trigger.Background=hover;};
        trigger.MouseLeave+=delegate{trigger.Background=Hit;};
        ShowChoice(null);
        return trigger;
    }
    public void ShowChoice(Choice choice){
        triggerText.Text=choice==null?Title:choice.alias;
        triggerText.Measure(new Size(Double.PositiveInfinity,Row));
        trigger.Width=Math.Max(TriggerMin,Math.Min(TriggerMax,Math.Ceiling(triggerText.DesiredSize.Width)+27));
        string tooltip=choice==null?"选择续聊模型":
            Title+" · "+choice.alias+(choice.source=="standalone"?"（独立配置）":"");
        trigger.ToolTip=tooltip+"\n点击模型直接续聊，Shift + 点击设为协作模型";
        AutomationProperties.SetName(trigger,tooltip);
        AutomationProperties.SetHelpText(trigger,"直发或设置协作模型");
    }
    public void Active(bool active){
        if(trigger!=null)trigger.Background=active||trigger.IsMouseOver?hover:Hit;
    }
    public void Status(string text){if(heading!=null)heading.Text=text;}
    private void AddButton(Button button){
        int index=rows.Count;
        button.MouseEnter+=delegate{if(button.IsEnabled)Highlight(index,false);};
        button.MouseLeave+=delegate{if(cursor==index)Highlight(-1,false);};
        rows.Add(button);
    }

    public void Build(List<ModelRow> models,Choice choice,Action<ModelRow> select,bool busy,int visible,string status){
        int count=Math.Max(1,Math.Min(visible,models.Count));
        Height=Heading+Row*count+Inset;
        double offset=scroll==null?0:scroll.VerticalOffset;
        string previous=cursor<0?null:rows[cursor].Tag as string;
        rows.Clear();cursor=-1;Marked=null;Reset=null;
        var grid=new Grid{Width=Width+Shadow*2,Height=Height+Shadow*2};
        var layer=new Border{CornerRadius=new CornerRadius(20),Margin=new Thickness(Shadow),
            Background=paper,BorderBrush=edge,BorderThickness=new Thickness(1)};
        layer.Effect=new System.Windows.Media.Effects.DropShadowEffect{
            Color=Colors.Black,Opacity=Dark ? .32 : .11,Direction=270,ShadowDepth=4,BlurRadius=18};
        grid.Children.Add(layer);
        var content=new DockPanel{Margin=new Thickness(Shadow+Inset,Shadow,Shadow+Inset,Shadow+Inset)};
        var header=new DockPanel{Height=Heading};
        if(choice!=null){
            Reset=Item("清除协作",!busy,()=>select(null),"清除本机偏好，已提交的任务继续运行");
            Reset.Width=86;Reset.Height=32;Reset.Tag="reset";
            Reset.Content=Label("清除协作",busy?muted:ink,15,12);
            DockPanel.SetDock(Reset,System.Windows.Controls.Dock.Right);header.Children.Add(Reset);
        }
        heading=Label(busy?"正在保存…":String.IsNullOrEmpty(status)?Title:status,muted,16.5,12);
        header.Children.Add(heading);
        DockPanel.SetDock(header,System.Windows.Controls.Dock.Top);content.Children.Add(header);
        var list=new StackPanel();
        if(models.Count==0){
            var empty=Label(String.IsNullOrEmpty(status)?"暂无授权，前往桌面端选择模型":status,muted,16,12);
            heading.Text=busy?"正在保存…":Title;
            list.Children.Add(new Border{Height=Row,Child=empty});
        }
        foreach(var model in models) {
            ModelRow m=model;
            bool current=choice!=null && choice.Matches(m);
            string hint=(m.Available?"点击直接续聊，Shift + 点击设为协作模型":"缺少凭据，暂不可用")+"\n"+m.Detail;
            var item=Item(m.Label,m.Available&&!busy,()=>select(m),hint);
            item.Tag=m.ModelId;
            if(current){
                var check=Icon("M 1,6 L 6,11 L 16,1",m.Available?ink:muted);
                var body=new DockPanel();
                DockPanel.SetDock(check,System.Windows.Controls.Dock.Right);
                var label=(TextBlock)item.Content;item.Content=null;
                body.Children.Add(check);body.Children.Add(label);item.Content=body;
                AutomationProperties.SetName(item,m.Label+"，当前选择");
                Marked=m.ModelId;
            }
            AddButton(item);list.Children.Add(item);
        }
        if(Reset!=null)AddButton(Reset);
        scroll=new ScrollViewer{Content=list,Focusable=false,VerticalScrollBarVisibility=ScrollBarVisibility.Hidden,
            HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled};
        if(count<models.Count){
            thumb=new Border{CornerRadius=new CornerRadius(6),Background=muted,Opacity=.53,Width=7,
                IsHitTestVisible=false,HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Top};
            scroll.Margin=new Thickness(0,0,11,0);
            scroll.ScrollChanged+=delegate{PositionThumb();};
            grid.Children.Add(thumb);
            scroll.ScrollToVerticalOffset(offset);
        }else thumb=null;
        content.Children.Add(scroll);grid.Children.Add(content);
        Frame=new Border{Width=grid.Width,Height=grid.Height,Child=grid};
        int restore=previous==null?-1:rows.FindIndex(b=>b.IsEnabled && (string)b.Tag==previous);
        if(restore>=0)Highlight(restore,false);
    }
    private void PositionThumb(){
        if(thumb==null || scroll.ExtentHeight<=0)return;
        double track=Height-Heading-Inset;
        thumb.Height=Math.Max(22,track*scroll.ViewportHeight/scroll.ExtentHeight);
        thumb.Margin=new Thickness(0,Shadow+Heading+(track-thumb.Height)*scroll.VerticalOffset/
            Math.Max(1,scroll.ScrollableHeight),Shadow+6,0);
    }
    public void Highlight(int index,bool keyboard) {
        if(cursor>=0)rows[cursor].Background=Hit;
        cursor=index;
        if(index<0)return;
        var button=rows[index];button.Background=hover;
        if(keyboard){button.Focus();button.BringIntoView();}
    }
    public bool Navigate(Key key,bool shift){
        bool down=key==Key.Down || key==Key.Home || key==Key.Tab && !shift;
        if(key==Key.Enter || key==Key.Space){
            if(cursor>=0 && rows[cursor].IsEnabled)
                rows[cursor].RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            return true;
        }
        if(!down && key!=Key.Up && key!=Key.End && key!=Key.Tab)return false;
        int at=cursor;
        if(key==Key.Home)at=-1;
        if(key==Key.End || (at<0&&!down))at=0;
        for(int n=0;n<rows.Count;n++){
            at=(at+(down?1:-1)+rows.Count)%rows.Count;
            if(rows[at].IsEnabled){Highlight(at,true);break;}
        }
        return true;
    }
}

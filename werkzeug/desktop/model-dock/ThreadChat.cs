using System;
using System.Linq;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Threading.Tasks;
using System.Text.RegularExpressions;

internal sealed class ThreadChat : Window {
    readonly ComboBox topics=new ComboBox{IsEditable=true,MaxDropDownHeight=300};
    readonly ComboBox models=new ComboBox();
    readonly TextBox context=Editor(), draft=Editor();
    readonly TextBlock status=new TextBlock{TextWrapping=TextWrapping.Wrap}, target=new TextBlock{TextWrapping=TextWrapping.Wrap};
    readonly Button load=new Button{Content="载入对话"},send=new Button(),sync=new Button{Content="同步到原对话"};
    readonly List<object> pending=new List<object>();
    List<ModelRow> rows;
    string id;
    bool busy,uncertain;
    static TextBox Editor(){
        return new TextBox{AcceptsReturn=true,TextWrapping=TextWrapping.Wrap,VerticalScrollBarVisibility=ScrollBarVisibility.Auto,Padding=new Thickness(10)};
    }
    public ThreadChat(){
        Title="Orchester  ·  继续对话";Width=720;Height=740;MinHeight=560;MinWidth=520;
        WindowStartupLocation=WindowStartupLocation.CenterScreen;FontSize=15;
        var panel=new DockPanel{Margin=new Thickness(22)};
        Content=panel;
        var top=new StackPanel();
        var bottom=new StackPanel();
        DockPanel.SetDock(top,System.Windows.Controls.Dock.Top);DockPanel.SetDock(bottom,System.Windows.Controls.Dock.Bottom);
        panel.Children.Add(top);panel.Children.Add(bottom);panel.Children.Add(context);
        top.Children.Add(new TextBlock{Text="选择 Codex 对话或粘贴对话 ID",FontSize=19,Margin=new Thickness(0,0,0,10)});
        var bar=new DockPanel();
        DockPanel.SetDock(load,System.Windows.Controls.Dock.Right);bar.Children.Add(load);bar.Children.Add(topics);top.Children.Add(bar);
        top.Children.Add(new TextBlock{Text="随消息发送的上下文  ·  可编辑或清空",Margin=new Thickness(0,14,0,6)});
        bottom.Children.Add(target);bottom.Children.Add(models);bottom.Children.Add(draft);
        draft.Height=90;draft.Margin=new Thickness(0,10,0,10);
        var actions=new DockPanel();
        DockPanel.SetDock(sync,System.Windows.Controls.Dock.Left);actions.Children.Add(sync);actions.Children.Add(send);
        bottom.Children.Add(actions);bottom.Children.Add(status);
        foreach(var b in new[]{load,send,sync})b.Padding=new Thickness(12,6,12,6);
        foreach(var b in new[]{target,status})b.Margin=new Thickness(0,8,0,8);
        #if !DOCK_TESTS
        try{topics.ItemsSource=Direct.Topics().Take(120).ToList();}catch{status.Text="无法列出会话，请粘贴 ID";}
        #endif
        topics.AddHandler(TextBox.TextChangedEvent,new TextChangedEventHandler(delegate{Refresh();}));
        models.SelectionChanged+=delegate{Refresh();};
        draft.TextChanged+=delegate{Refresh();};
        draft.PreviewKeyDown+=delegate(object sender,KeyEventArgs e){
            if(e.Key==Key.Enter && Keyboard.Modifiers==ModifierKeys.Control && send.IsEnabled){e.Handled=true;Send();}
        };
        load.Click+=delegate{LoadThread();};send.Click+=delegate{Send();};sync.Click+=delegate{Sync();};
        Closing+=delegate(object s,System.ComponentModel.CancelEventArgs e){e.Cancel=true;Hide();};
    }
    public void Open(List<ModelRow> list,ModelRow selected){
        if(!busy){
            rows=list.Where(r=>r.Available).ToList();
            models.ItemsSource=rows.Select(r=>r.Label).ToList();
            models.SelectedIndex=rows.IndexOf(selected);
        }
        Refresh();Show();WindowState=WindowState.Normal;Activate();
    }
    string Selected(){
        return Regex.Match(topics.Text.Trim(),@"(?i)[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$").Value.ToLowerInvariant();
    }
    ModelRow Model {get{return models.SelectedIndex<0?null:rows[models.SelectedIndex];}}
    void Refresh(){
        var m=Model;
        bool ready=id!=null && id==Selected()&&!busy;
        topics.IsEnabled=load.IsEnabled=!busy;
        models.IsEnabled=!busy;
        context.IsReadOnly=draft.IsReadOnly=busy;
        send.IsEnabled=ready && m!=null && !String.IsNullOrWhiteSpace(draft.Text);
        sync.IsEnabled=ready && pending.Count>0&&!uncertain;
        target.Text=m==null?"":m.Detail;
        send.Content="直接发送给 "+(m==null?"":m.Alias)+"   Ctrl + Enter";
    }
    async void LoadThread(){
        string next=Selected();
        if(next==""){status.Text="请选择对话或输入完整 ID";return;}
        if(id!=null && MessageBox.Show(this,"重新载入会丢弃窗口内的编辑、草稿和未同步消息。继续吗？","载入对话",MessageBoxButton.YesNo)!=MessageBoxResult.Yes)return;
        busy=true;Refresh();status.Text="正在读取本地记录…";
        try{
            context.Text=await Task.Run(()=>Direct.History(next));
            context.ScrollToEnd();draft.Clear();pending.Clear();uncertain=false;id=next;
            status.Text="已载入 "+id+"。请核对上方文字和接收方，原窗口的发送按钮仍使用官方模型。";
        }catch{status.Text="无法读取该本地对话，请检查 ID 或会话是否已归档。";}
        finally{busy=false;Refresh();}
    }
    async void Send(){
        if(!send.IsEnabled)return;
        string previous=context.Text,q=draft.Text;
        var m=Model;
        busy=true;Refresh();status.Text="等待 "+m.Alias+" 回复…";
        try{
            var answer=await Task.Run(()=>Direct.Ask(m.ModelId,previous,q));
            string reply="["+m.Alias+"] "+answer;
            pending.Add(Direct.Message(true,q));pending.Add(Direct.Message(false,reply));
            context.Text=(previous+"\n\n我 · "+q+"\n\n"+reply).Trim();
            context.ScrollToEnd();draft.Clear();status.Text="已回复，可切换模型继续。未同步 "+pending.Count/2+" 轮。";
        }catch(System.Net.WebException ex){
            var http=ex.Response as System.Net.HttpWebResponse;
            status.Text=m.Alias+(http==null?" 连接失败，请检查桌面网关":" 返回 HTTP "+(int)http.StatusCode)+"。已保留草稿，未自动重发。";
            if(http!=null)http.Dispose();
        }catch{status.Text="请求失败。请检查 Orchester 桌面端、Responses 授权与网络。草稿已保留，未切换到 GPT。";}
        finally{busy=false;Refresh();}
    }
    async void Sync(){
        if(!sync.IsEnabled)return;
        if(MessageBox.Show(this,"请先确认原对话已停止运行。将把本窗口新增的 "+pending.Count/2+" 轮原始问答加入 "+id+" 的模型上下文。原生列表可能不显示，重新载入后官方模型可读取。继续吗？","同步上下文",MessageBoxButton.YesNo)!=MessageBoxResult.Yes)return;
        busy=true;Refresh();
        try{
            await Task.Run(()=>Direct.Sync(id,pending.ToArray()));
            pending.Clear();status.Text="已同步。请重新载入原对话再使用官方模型。";
        }catch{uncertain=true;status.Text="无法确认同步结果，已暂停重复提交。请先核对原对话。";}
        finally{busy=false;Refresh();}
    }
}
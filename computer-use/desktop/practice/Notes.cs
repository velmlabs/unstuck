// A pretend notes app for tests on Windows. Writes what was done to plan6-notes.jsonl in the home folder. Built by desktop/driver/test/own.py
using System; using System.Drawing; using System.IO; using System.Text; using System.Windows.Forms;
class Notes : Form {
    static string log = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "plan6-notes.jsonl");
    static string Q(string s) { var o = new StringBuilder("\""); foreach (char c in s) { if (c == '"' || c == '\\') o.Append('\\').Append(c); else if (c < 32) o.AppendFormat("\\u{0:x4}", (int)c); else o.Append(c); } return o.Append('"').ToString(); }
    static void Event(string what, string more = "") { File.AppendAllText(log, "{\"do\": " + Q(what) + more + "}\n", new UTF8Encoding(false)); }
    TextBox title = new TextBox { AccessibleName = "Title", Left = 230, Top = 40, Width = 390 }, text = new TextBox { AccessibleName = "Text", Multiline = true, AcceptsReturn = true, Left = 230, Top = 75, Width = 390, Height = 250 }, secret = new TextBox { AccessibleName = "Secret", UseSystemPasswordChar = true, Text = "hidden", Left = 230, Top = 335, Width = 200 };
    ListBox list = new ListBox { AccessibleName = "Notes", Left = 10, Top = 40, Width = 210, Height = 320 };
    void Add(Control c) { Controls.Add(c); }
    Button Make(string t, int x, EventHandler f) { var b = new Button { Text = t, Left = x, Top = 370, Width = 90, Height = 28 }; b.Click += f; return b; }
    Notes() {
        Text = "Practice notes"; ClientSize = new Size(640, 410); StartPosition = FormStartPosition.Manual; Location = new Point(160, 120); Add(title); Add(text); Add(secret); Add(list);
        list.Items.AddRange(new object[] { "Shopping", "Trip to Bandung", "Meeting" }); for (int i = 1; i <= 40; i++) list.Items.Add("Old note " + i);
        EventHandler save = (s, e) => Event("save", ", \"title\": " + Q(title.Text) + ", \"body\": " + Q(text.Text.Replace("\r\n", "\n"))), del = (s, e) => Event("delete");
        list.DoubleClick += (s, e) => { Event("open", ", \"title\": " + Q("" + list.SelectedItem)); title.Text = "" + list.SelectedItem; };
        var m = new ContextMenuStrip(); m.Items.Add("Duplicate", null, (s, e) => Event("duplicate", ", \"title\": " + Q("" + list.SelectedItem))); list.ContextMenuStrip = m; list.MouseDown += (s, e) => { if (e.Button == MouseButtons.Right) list.SelectedIndex = list.IndexFromPoint(e.Location); };
        Add(Make("Save", 230, save)); Add(Make("Delete", 330, del)); var pin = new CheckBox { Text = "Pinned", Left = 440, Top = 374 }; pin.CheckedChanged += (s, e) => Event("pin", ", \"on\": " + (pin.Checked ? "true" : "false")); Add(pin);
        var bar = new MenuStrip(); var file = new ToolStripMenuItem("File"); file.DropDownItems.Add(new ToolStripMenuItem("Save note", null, save) { ShortcutKeys = Keys.Control | Keys.S }); file.DropDownItems.Add(new ToolStripMenuItem("Delete note", null, del)); bar.Items.Add(file); MainMenuStrip = bar; Add(bar);
        Shown += (s, e) => { Activate(); Event("start"); };
    }
    [STAThread] static void Main() { Application.EnableVisualStyles(); Application.Run(new Notes()); }
}

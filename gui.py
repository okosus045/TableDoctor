#!/usr/bin/env python3
"""TableDoctor native desktop UI; no web service or uploads."""
from pathlib import Path
import json
import queue
import threading
import tkinter as tk
from tkinter import filedialog, messagebox, ttk

import tabledoctor as core

BG='#101b26'; PANEL='#1b2936'; BORDER='#354958'; TEXT='#eaf2f8'; MUTED='#9aafc3'; ACCENT='#60d8bc'; WARN='#f6cc89'; BAD='#ff8d97'
FONT=('Segoe UI',10)


class App:
    def __init__(self,root):
        self.root=root;root.title('TableDoctor');root.geometry('1110x720');root.minsize(890,640);root.configure(bg=BG);root.protocol('WM_DELETE_WINDOW',self.close)
        self.file=tk.StringVar(value='No file selected');self.encoding=tk.StringVar(value='auto');self.delimiter=tk.StringVar(value='auto');self.header=tk.BooleanVar(value=True)
        self.outdel=tk.StringVar(value='comma');self.outenc=tk.StringVar(value='utf-8-sig');self.formula=tk.StringVar(value='escape');self.ragged=tk.StringVar(value='reject')
        self.status=tk.StringVar(value='Select a local CSV or TSV file.');self.summary=tk.StringVar(value='No audit yet');self.format=tk.StringVar(value='Encoding and delimiter not yet determined.')
        self.source=None;self.audited_file=None;self.report=None;self.worker=None;self.cancel=None;self.events=queue.Queue();self.closing=False
        self.theme();self.layout();root.after(90,self.poll)

    def theme(self):
        s=ttk.Style(self.root);s.theme_use('clam');s.configure('.',font=FONT,background=BG,foreground=TEXT,bordercolor=BORDER)
        s.configure('TFrame',background=BG);s.configure('Panel.TFrame',background=PANEL);s.configure('TLabel',background=BG,foreground=TEXT);s.configure('Title.TLabel',font=('Segoe UI',26,'bold'));s.configure('Sub.TLabel',foreground=MUTED);s.configure('Accent.TLabel',foreground=ACCENT,font=('Segoe UI',10,'bold'))
        s.configure('Card.TLabel',background=PANEL,foreground=TEXT,font=('Segoe UI',13,'bold'));s.configure('Panel.TLabel',background=PANEL,foreground=TEXT);s.configure('Muted.TLabel',background=PANEL,foreground=MUTED,font=('Segoe UI',9));s.configure('Summary.TLabel',background=PANEL,foreground=ACCENT,font=('Segoe UI',12,'bold'))
        s.configure('TCombobox',fieldbackground=BG,background=BORDER,foreground=TEXT,arrowcolor=TEXT,padding=3);s.map('TCombobox',fieldbackground=[('readonly',BG)],foreground=[('readonly',TEXT)])
        s.configure('TCheckbutton',background=PANEL,foreground=TEXT,indicatorcolor=BG);s.map('TCheckbutton',background=[('active',PANEL)],indicatorcolor=[('selected',ACCENT)])
        s.configure('TButton',background=BORDER,foreground=TEXT,borderwidth=0,padding=(11,4));s.map('TButton',background=[('active','#486171'),('disabled',PANEL)],foreground=[('disabled',MUTED)])
        s.configure('Primary.TButton',background=ACCENT,foreground=BG,font=('Segoe UI',10,'bold'));s.map('Primary.TButton',background=[('active','#8aebd8'),('disabled',BORDER)],foreground=[('disabled',MUTED)])
        s.configure('Treeview',background=BG,fieldbackground=BG,foreground=TEXT,borderwidth=0,rowheight=26);s.configure('Treeview.Heading',background=BORDER,foreground=TEXT,font=('Segoe UI',9,'bold'),padding=6);s.map('Treeview',background=[('selected','#365f63')],foreground=[('selected',TEXT)])
        s.configure('TNotebook',background=PANEL,borderwidth=0);s.configure('TNotebook.Tab',background=PANEL,foreground=MUTED,padding=(12,4));s.map('TNotebook.Tab',background=[('selected',BORDER)],foreground=[('selected',TEXT)])
        s.configure('Horizontal.TProgressbar',troughcolor=BORDER,background=ACCENT,bordercolor=BORDER)

    def layout(self):
        main=ttk.Frame(self.root,padding=(18,10));main.pack(fill='both',expand=True);main.columnconfigure(0,weight=2);main.columnconfigure(1,weight=4);main.rowconfigure(2,weight=1)
        head=ttk.Frame(main);head.grid(row=0,column=0,columnspan=2,sticky='ew');ttk.Label(head,text='TableDoctor',style='Title.TLabel').pack(side='left');ttk.Label(head,text='LOCAL TABLE AUDIT   /   '+core.VERSION,style='Accent.TLabel').pack(side='right')
        ttk.Label(main,text='Find table format and quality problems without uploading or modifying the original.',style='Sub.TLabel').grid(row=1,column=0,columnspan=2,sticky='w',pady=(4,8))
        left=ttk.Frame(main,style='Panel.TFrame',padding=10);left.grid(row=2,column=0,sticky='nsew',padx=(0,7));left.columnconfigure(0,weight=1);left.columnconfigure(1,weight=1)
        ttk.Label(left,text='01   Input table',style='Card.TLabel').grid(row=0,column=0,columnspan=2,sticky='w')
        self.choose=ttk.Button(left,text='Choose CSV / TSV…',style='Primary.TButton',command=self.browse);self.choose.grid(row=1,column=0,columnspan=2,sticky='ew',pady=(6,3));ttk.Label(left,textvariable=self.file,style='Muted.TLabel',wraplength=285).grid(row=2,column=0,columnspan=2,sticky='w')
        self.label(left,'Encoding',3,0);self.label(left,'Delimiter',3,1)
        ttk.Combobox(left,textvariable=self.encoding,values=core.ENCODINGS,state='readonly',width=10).grid(row=4,column=0,sticky='ew',padx=(0,4));ttk.Combobox(left,textvariable=self.delimiter,values=['auto',*core.DELIMITERS],state='readonly',width=10).grid(row=4,column=1,sticky='ew',padx=(4,0))
        ttk.Checkbutton(left,text='First record is header',variable=self.header).grid(row=5,column=0,columnspan=2,sticky='w',pady=(8,0))
        self.audit_button=ttk.Button(left,text='Audit table',style='Primary.TButton',command=self.start_audit);self.audit_button.grid(row=6,column=0,columnspan=2,sticky='ew',pady=(9,0))
        self.cancel_button=ttk.Button(left,text='Cancel operation',command=self.stop,state='disabled');self.cancel_button.grid(row=7,column=0,columnspan=2,sticky='ew',pady=(6,0))
        ttk.Separator(left,orient='horizontal').grid(row=8,column=0,columnspan=2,sticky='ew',pady=6)
        ttk.Label(left,text='03   Normalized copy',style='Card.TLabel').grid(row=9,column=0,columnspan=2,sticky='w')
        self.label(left,'Output delimiter',10,0);self.label(left,'Output encoding',10,1)
        ttk.Combobox(left,textvariable=self.outdel,values=list(core.DELIMITERS),state='readonly',width=10).grid(row=11,column=0,sticky='ew',padx=(0,4));ttk.Combobox(left,textvariable=self.outenc,values=['utf-8-sig','utf-8'],state='readonly',width=10).grid(row=11,column=1,sticky='ew',padx=(4,0))
        self.label(left,'Formula-like cells',12,0);self.label(left,'Ragged rows',12,1)
        ttk.Combobox(left,textvariable=self.formula,values=['escape','preserve'],state='readonly',width=10).grid(row=13,column=0,sticky='ew',padx=(0,4));ttk.Combobox(left,textvariable=self.ragged,values=['reject','preserve','pad-short'],state='readonly',width=10).grid(row=13,column=1,sticky='ew',padx=(4,0))
        ttk.Label(left,text='Default output escapes possible spreadsheet formulas and refuses ragged rows. No data is truncated. Export re-audits the source.',style='Muted.TLabel',wraplength=285).grid(row=14,column=0,columnspan=2,sticky='w',pady=(9,6))
        self.export_button=ttk.Button(left,text='Export new table…',style='Primary.TButton',command=self.export,state='disabled');self.export_button.grid(row=15,column=0,columnspan=2,sticky='ew',pady=(5,0))
        self.report_button=ttk.Button(left,text='Save aggregate report…',command=self.save_report,state='disabled');self.report_button.grid(row=16,column=0,columnspan=2,sticky='ew',pady=(6,0))
        ttk.Label(left,text='No original file changes. Reports contain counts and indexes, not row values.',style='Muted.TLabel',wraplength=285).grid(row=17,column=0,columnspan=2,sticky='w',pady=(5,0))

        right=ttk.Frame(main,style='Panel.TFrame',padding=10);right.grid(row=2,column=1,sticky='nsew',padx=(7,0));right.columnconfigure(0,weight=1);right.rowconfigure(4,weight=1)
        ttk.Label(right,text='02   Quality report',style='Card.TLabel').grid(row=0,column=0,sticky='w');ttk.Label(right,textvariable=self.summary,style='Summary.TLabel',wraplength=550).grid(row=1,column=0,sticky='w',pady=(8,2));ttk.Label(right,textvariable=self.format,style='Muted.TLabel',wraplength=550).grid(row=2,column=0,sticky='w',pady=(2,7))
        self.progress=ttk.Progressbar(right,mode='indeterminate');self.progress.grid(row=3,column=0,sticky='ew',pady=(4,10))
        book=ttk.Notebook(right);book.grid(row=4,column=0,sticky='nsew');self.book=book
        overview=ttk.Frame(book,padding=6);columns=ttk.Frame(book,padding=6);issues=ttk.Frame(book,padding=6);sample=ttk.Frame(book,padding=6)
        book.add(overview,text='Overview');book.add(columns,text='Columns');book.add(issues,text='Row lengths');book.add(sample,text='Private sample')
        self.overview=self.text_box(overview,12);self.set_text(self.overview,'No audit yet. Choose the file and run an audit. Every report is aggregate by default.')
        self.columns=self.tree_box(columns,[('index','COL',50),('empty','EMPTY',65),('absent','ABSENT',65),('filled','FILLED',65),('types','TYPE EVIDENCE',220),('formula','FORMULAS',75)])
        self.columns.tag_configure('mixed',foreground=WARN);self.columns.tag_configure('empty',foreground=BAD)
        self.issues=self.tree_box(issues,[('record','RECORD',95),('line','END LINE',95),('expected','EXPECTED',95),('actual','ACTUAL',95)])
        self.issues.tag_configure('bad',foreground=BAD)
        self.preview_button=ttk.Button(sample,text='Reveal first rows locally…',command=self.preview,state='disabled');self.preview_button.pack(anchor='w',pady=(0,7));self.sample=self.text_box(sample,10);self.set_text(self.sample,'Hidden by default. Reveal explicitly to see up to 8 rows / 20 columns, with each cell shortened to 200 characters. Values may be sensitive.')
        ttk.Label(main,textvariable=self.status,style='Accent.TLabel',wraplength=850).grid(row=3,column=0,columnspan=2,sticky='w',pady=(6,0))

    def label(self,parent,text,row,col):ttk.Label(parent,text=text,style='Muted.TLabel').grid(row=row,column=col,sticky='w',padx=(4,0) if col==1 else (0,0),pady=(9,3))
    def text_box(self,parent,height):
        frame=ttk.Frame(parent);frame.pack(fill='both',expand=True);frame.columnconfigure(0,weight=1);frame.rowconfigure(0,weight=1)
        text=tk.Text(frame,bg=BG,fg=TEXT,relief='flat',wrap='word',padx=10,pady=9,font=FONT,width=45,height=height,state='disabled');scroll=ttk.Scrollbar(frame,orient='vertical',command=text.yview);text.configure(yscrollcommand=scroll.set);text.grid(row=0,column=0,sticky='nsew');scroll.grid(row=0,column=1,sticky='ns');return text
    def tree_box(self,parent,cols):
        frame=ttk.Frame(parent);frame.pack(fill='both',expand=True);frame.columnconfigure(0,weight=1);frame.rowconfigure(0,weight=1);tree=ttk.Treeview(frame,columns=[a for a,_,_ in cols],show='headings',height=6)
        for key,title,width in cols:tree.heading(key,text=title);tree.column(key,width=width,minwidth=40)
        vs=ttk.Scrollbar(frame,orient='vertical',command=tree.yview);hs=ttk.Scrollbar(frame,orient='horizontal',command=tree.xview);tree.configure(yscrollcommand=vs.set,xscrollcommand=hs.set);tree.grid(row=0,column=0,sticky='nsew');vs.grid(row=0,column=1,sticky='ns');hs.grid(row=1,column=0,sticky='ew');return tree
    @staticmethod
    def set_text(widget,text):widget.configure(state='normal');widget.delete('1.0','end');widget.insert('1.0',text);widget.configure(state='disabled')
    def browse(self):
        if self.worker and self.worker.is_alive():return
        path=filedialog.askopenfilename(parent=self.root,title='Select local table',filetypes=[('CSV/TSV','*.csv *.tsv *.txt'),('All files','*')]);
        if path:self.source=Path(path);self.file.set(self.source.name);self.clear();self.status.set('Selected file; choose format or auto-detect.')
    def clear(self):
        self.report=None;self.audited_file=None;self.summary.set('No audit yet');self.format.set('Encoding and delimiter not yet determined.');self.columns.delete(*self.columns.get_children());self.issues.delete(*self.issues.get_children());self.set_text(self.overview,'No audit yet.');self.set_text(self.sample,'Hidden by default. No report contains row values.');
        for b in (self.export_button,self.report_button,self.preview_button):b.configure(state='disabled')
    def busy(self,worker):
        self.cancel=threading.Event();self.progress.start(14)
        for b in (self.choose,self.audit_button,self.export_button,self.report_button,self.preview_button):b.configure(state='disabled')
        self.cancel_button.configure(state='normal');self.worker=threading.Thread(target=worker,daemon=False);self.worker.start()
    def start_audit(self):
        if self.worker and self.worker.is_alive():return
        if self.source is None:messagebox.showinfo('Select a file','Choose a CSV or TSV file first.',parent=self.root);return
        source=self.source;enc=self.encoding.get();delim=self.delimiter.get();header=self.header.get();self.clear();self.status.set('Reading records locally…')
        def work():
            try:r=core.audit(source,enc,delim,header,cancel=self.cancel,progress=lambda n:self.events.put(('progress',n)));self.events.put(('audit',(source,r)))
            except core.Cancelled:self.events.put(('cancelled',None))
            except (core.InputError,ValueError,OSError) as exc:self.events.put(('error',str(exc)))
        self.busy(work)
    def poll(self):
        try:
            while True:
                kind,data=self.events.get_nowait()
                if kind=='progress':self.status.set(f'Processing locally · {data:,} records');continue
                self.progress.stop();self.cancel_button.configure(state='disabled');self.choose.configure(state='normal');self.audit_button.configure(state='normal')
                if kind=='audit':self.audited_file,self.report=data;self.render();self.status.set('Audit complete. Review shape, formula and type warnings.')
                elif kind=='export':self.status.set(f"New file written: {data['records_written']:,} records, {data['formula_cells_escaped']:,} formula-like cells escaped.");messagebox.showinfo('Export finished',data['note'],parent=self.root)
                elif kind=='preview':self.set_text(self.sample,json.dumps(data,ensure_ascii=True,indent=2));self.status.set('Private preview revealed locally. It is not in the aggregate report.')
                elif kind=='cancelled':self.status.set('Cancelled. No completed operation result.')
                else:self.status.set('Operation failed.');messagebox.showerror('TableDoctor',data,parent=self.root)
                if self.report:
                    self.report_button.configure(state='normal');self.preview_button.configure(state='normal');self.export_button.configure(state='normal' if self.report['complete'] else 'disabled')
        except queue.Empty:pass
        if self.closing and not (self.worker and self.worker.is_alive()):self.root.destroy();return
        self.root.after(90,self.poll)
    def render(self):
        r=self.report;fmt=r['format'];self.summary.set(f"{r['records']:,} records · {r['expected_columns']} columns · {r['ragged_records']:,} ragged · {'complete' if r['complete'] else 'incomplete'}");self.format.set(f"{fmt['encoding']} / {fmt['delimiter']} · {fmt['encoding_evidence']}")
        lines=[f"Data records: {r['data_rows']:,}",f"Duplicate occurrences: {r['duplicate_occurrences']:,} in {r['duplicate_groups']:,} group(s)",f"Empty columns: {r['empty_columns'] or 'none'}",f"Entirely absent columns: {r['absent_columns'] or 'none'}",f"Mixed type families: {r['mixed_type_columns'] or 'none'}",f"Formula-like cells: {r['formula_risk_cells']:,} ({r['formula_risk_header_cells']} in header)",f"Cells containing NUL: {r['nul_cells']}",f"Short rows: {r['short_records']} · Long rows: {r['long_records']}",'','Delimiter sample evidence (up to 40 records):']
        for name,c in fmt['delimiter_candidates'].items():lines.append(f"  {name}: {c['modal_columns']} columns, {c['matching_rows']}/{c['rows_sampled']} matching")
        lines.extend(['','Notes:']+fmt['notes']+[x['message'] for x in r['errors']]);lines.append('Type labels are lexical evidence; no value is coerced.');self.set_text(self.overview,'\n'.join(lines))
        self.columns.delete(*self.columns.get_children());self.issues.delete(*self.issues.get_children())
        for c in r['columns']:
            types=' · '.join(f'{key} {count}' for key,count in c['types'].items()) or '—';tags=('empty',) if c['all_observed_empty'] or c['all_data_absent'] else ('mixed',) if c['mixed_type_families'] else ()
            self.columns.insert('','end',values=(c['column'],c['empty'],c['absent'],c['nonempty'],types,c['formula_risk']),tags=tags)
        for issue in r['row_length_issues']:self.issues.insert('','end',values=(issue['record'],issue['physical_line_end'],issue['expected'],issue['actual']),tags=('bad',))
        self.set_text(self.sample,'Hidden by default. Reveal only if you intend to view private row values.');self.book.select(0)
    def preview(self):
        if not self.report or self.worker and self.worker.is_alive():return
        if not messagebox.askyesno('Reveal private row values?','Display up to 8 records from the selected local file? The sample may contain personal data. It will not be added to the report.',parent=self.root):return
        source=self.audited_file;fmt=self.report['format'];self.book.select(3);self.status.set('Reading a small private sample…')
        def work():
            try:self.events.put(('preview',core.preview_values(source,fmt['encoding'],fmt['delimiter'],cancel=self.cancel)))
            except core.Cancelled:self.events.put(('cancelled',None))
            except (core.InputError,ValueError,OSError,UnicodeError,core.csv.Error) as exc:self.events.put(('error','Could not display sample with selected format.'))
        self.busy(work)
    def export(self):
        if not self.report or self.worker and self.worker.is_alive():return
        if not self.report['complete']:return
        if self.report['format']['delimiter_requested']=='auto' and self.report['format']['notes']:
            messagebox.showwarning('Confirm source delimiter','Automatic delimiter evidence is limited. Choose the source delimiter explicitly and run the audit again before exporting.',parent=self.root);return
        formula=self.formula.get();ragged=self.ragged.get();outdel=self.outdel.get();outenc=self.outenc.get()
        if formula=='preserve' and not messagebox.askyesno('Preserve formula-like cells?','Formula-like values may execute as formulas in a spreadsheet. Preserve them in the new copy instead of prefixing an apostrophe?',parent=self.root):return
        if ragged!='reject' and not messagebox.askyesno('Ragged-row policy','This policy keeps all field values. Preserve uneven row lengths or pad only short rows as selected?',parent=self.root):return
        path=filedialog.asksaveasfilename(parent=self.root,defaultextension='.tsv' if outdel=='tab' else '.csv',initialfile='normalized.tsv' if outdel=='tab' else 'normalized.csv',filetypes=[('Table','*.csv *.tsv'),('All files','*')]);
        if not path:return
        source=self.audited_file;fmt=self.report['format'];header=self.report['header'];self.status.set('Rechecking source and preparing new file…')
        def work():
            try:r=core.safe_export(source,Path(path),fmt['encoding'],fmt['delimiter'],header,outdel,outenc,formula,ragged,cancel=self.cancel,progress=lambda n:self.events.put(('progress',n)));self.events.put(('export',r))
            except core.Cancelled:self.events.put(('cancelled',None))
            except (core.InputError,ValueError,OSError,UnicodeError,core.csv.Error) as exc:self.events.put(('error',str(exc)))
        self.busy(work)
    def save_report(self):
        if not self.report:return
        path=filedialog.asksaveasfilename(parent=self.root,defaultextension='.json',initialfile='tabledoctor-report.json',filetypes=[('JSON report','*.json')]);
        if path:
            try:
                with Path(path).open('x',encoding='utf-8') as f:json.dump(self.report,f,ensure_ascii=True,indent=2);f.write('\n')
                self.status.set('Aggregate report saved without row values or headers.')
            except OSError as err:messagebox.showerror('Could not save report',str(err),parent=self.root)
    def stop(self):
        if self.cancel:self.cancel.set();self.cancel_button.configure(state='disabled');self.status.set('Cancelling…')
    def close(self):
        if self.worker and self.worker.is_alive():self.closing=True;self.stop()
        else:self.root.destroy()


def main():
    root=tk.Tk();App(root);root.mainloop()

if __name__=='__main__':main()

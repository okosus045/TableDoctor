import csv
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest import mock

import tabledoctor as td


class TableTests(unittest.TestCase):
    def setUp(self):self.tmp=tempfile.TemporaryDirectory();self.root=Path(self.tmp.name);self.src=self.root/'source.csv';self.dest=self.root/'normalized.csv';self.script=Path(td.__file__).resolve()
    def tearDown(self):self.tmp.cleanup()
    def text(self,text,encoding='utf-8'):self.src.write_bytes(text.encode(encoding));return self.src
    def rows(self,rows,delimiter=','):
        with self.src.open('w',encoding='utf-8',newline='') as f:csv.writer(f,delimiter=delimiter).writerows(rows)
        return self.src
    def audit(self,**params):return td.audit(self.src,**params)
    def output_rows(self,delimiter=',',encoding='utf-8-sig'):
        with self.dest.open(encoding=encoding,newline='') as f:return list(csv.reader(f,delimiter=delimiter))
    def cli(self,operation,*args):return subprocess.run([sys.executable,str(self.script),operation,'--file',str(self.src),*map(str,args)],capture_output=True,text=True,timeout=20)
    def test_quality_and_private_aggregate(self):
        self.rows([['private-header','number','empty'],['private-value','17',''],['private-value','17',''],['other','text',' ']])
        r=self.audit();self.assertTrue(r['complete']);self.assertEqual(r['expected_columns'],3);self.assertEqual(r['records'],4);self.assertEqual(r['data_rows'],3);self.assertEqual(r['duplicate_occurrences'],1);self.assertEqual(r['duplicate_groups'],1);self.assertEqual(r['empty_columns'],[3]);self.assertEqual(r['mixed_type_columns'],[2]);self.assertNotIn('private-value',json.dumps(r));self.assertNotIn('private-header',json.dumps(r))
    def test_tsv_detection(self):
        self.rows([['a','b'],['x','1'],['y','2']],delimiter='\t');self.assertEqual(self.audit()['format']['delimiter'],'tab')
    def test_semicolon_with_decimal_comma(self):
        self.text('name;price\nA;1,25\nB;2,30\n');self.assertEqual(self.audit()['format']['delimiter'],'semicolon')
    def test_utf8_bom(self):
        self.text('имя,число\nпример,1\n','utf-8-sig');self.assertEqual(self.audit()['format']['encoding'],'utf-8-sig')
    def test_utf16_bom(self):
        self.text('имя\tчисло\nпример\t1\n','utf-16');r=self.audit();self.assertEqual(r['format']['encoding'],'utf-16');self.assertEqual(r['expected_columns'],2)
    def test_legacy_requires_choice(self):
        self.text('имя;число\nпример;1\n','cp1251')
        with self.assertRaises(td.InputError):self.audit()
        self.assertTrue(self.audit(encoding='cp1251',delimiter='semicolon')['complete'])
    def test_bomless_utf16_requires_choice(self):
        self.text('a,b\nx,y\n','utf-16-le')
        with self.assertRaises(td.InputError):self.audit()
        self.assertTrue(self.audit(encoding='utf-16-le',delimiter='comma')['complete'])
    def test_invalid_encoding_after_sample(self):
        self.src.write_bytes(b'a,b\n'+b'x,y\n'*20000+b'\xff,z\n');r=self.audit();self.assertFalse(r['complete']);self.assertIn('encoding',[x['code'] for x in r['errors']])
    def test_ragged_lengths_and_multiline(self):
        self.text('a,b\n"line\nnext",x\nshort\nlong,1,2\n');r=self.audit(delimiter='comma');self.assertEqual(r['ragged_records'],2);self.assertEqual(r['short_records'],1);self.assertEqual(r['long_records'],1);self.assertEqual(r['row_length_issues'][0]['record'],3);self.assertEqual(r['row_length_issues'][0]['physical_line_end'],4)
    def test_absent_column(self):
        self.text('a,b\nx\ny\n');r=self.audit(delimiter='comma');self.assertEqual(r['absent_columns'],[2]);self.assertEqual(r['columns'][1]['absent'],2)
    def test_bad_quoting(self):
        self.text('a,b\n"unterminated,x\n');r=self.audit(delimiter='comma');self.assertFalse(r['complete']);self.assertIn('csv-syntax',[x['code'] for x in r['errors']]);
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,delimiter='comma')
        self.assertFalse(self.dest.exists())
    def test_type_evidence_not_coercion(self):
        self.rows([['num','date','bool'],['001','2024-02-29','TRUE'],['1.5','2024-03-01','false']]);r=self.audit();self.assertEqual(r['columns'][0]['types'],{'integer-like':1,'decimal-like':1});self.assertFalse(r['columns'][0]['mixed_type_families']);self.assertEqual(r['columns'][1]['types'],{'ISO-date-like':2});self.assertEqual(r['columns'][2]['types'],{'boolean-like':2})
    def test_digest_row_encoding(self):self.assertNotEqual(td.row_digest(['ab','c']),td.row_digest(['a','bc']));self.assertNotEqual(td.row_digest([]),td.row_digest(['']))
    def test_formula_risk_patterns(self):
        for value in ('=1+1','  +1','-2','@A','\ttext','\rtext','\ntext','\ufeff=1','＝1'):
            self.assertTrue(td.formula_risky(value),repr(value));self.assertTrue(td.escaped_cell(value).startswith("'"))
        self.assertFalse(td.formula_risky('alpha'));self.assertFalse(td.formula_risky("'=1"))
    def test_export_escape_header_and_data(self):
        rows=[['=header','normal'],['=1+1','text'],[' -2','\tvalue']];self.rows(rows);before=self.src.read_bytes();r=td.safe_export(self.src,self.dest,delimiter='comma');self.assertEqual(r['formula_cells_escaped'],4);self.assertEqual(self.output_rows(),[["'=header","normal"],["'=1+1","text"],["' -2","'\tvalue"]]);self.assertEqual(self.src.read_bytes(),before);self.assertFalse(list(self.root.glob('.tabledoctor-*')))
    def test_preserve_formula_explicit(self):
        self.rows([['a','b'],['=1+1','val']]);r=td.safe_export(self.src,self.dest,delimiter='comma',formula='preserve');self.assertEqual(r['formula_cells_escaped'],0);self.assertEqual(self.output_rows()[1][0],'=1+1')
    def test_export_ragged_reject_default(self):
        self.text('a,b\nx\n');
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,delimiter='comma')
        self.assertFalse(self.dest.exists())
    def test_export_pad_short(self):
        self.text('a,b\nx\ny,z\n');r=td.safe_export(self.src,self.dest,delimiter='comma',ragged='pad-short');self.assertEqual(r['rows_padded'],1);self.assertEqual(self.output_rows(),[['a','b'],['x',''],['y','z']])
    def test_export_long_refuses_padding(self):
        self.text('a,b\nx,y,z\n');
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,delimiter='comma',ragged='pad-short')
        self.assertFalse(self.dest.exists())
    def test_export_preserve_shape(self):
        self.text('a,b\nx,y,z\nshort\n');td.safe_export(self.src,self.dest,delimiter='comma',ragged='preserve',out_delimiter='tab',out_encoding='utf-8');self.assertEqual(self.output_rows('\t','utf-8'),[['a','b'],['x','y','z'],['short']])
    def test_export_existing_or_source_refused(self):
        self.rows([['a','b'],['x','y']]);self.dest.write_text('keep')
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,delimiter='comma')
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.src,delimiter='comma')
        self.assertEqual(self.dest.read_text(),'keep')
    def test_auto_uncertainty_requires_explicit_delimiter(self):
        self.text('a,b\n');self.assertTrue(self.audit()['format']['notes']);
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest)
        td.safe_export(self.src,self.dest,delimiter='comma');self.assertTrue(self.dest.exists())
    def test_ambiguous_multiline_delimiter_blocks_auto_export(self):
        self.src.write_text('name;label,secret\nalice,"PRIVATE_ONE;part1\nPRIVATE_TWO;part2"\nbob,"PRIVATE_THREE;part3\nPRIVATE_FOUR;part4"\n',encoding='utf-8')
        report=self.audit()
        self.assertTrue(any('Multiple plausible delimiters' in note for note in report['format']['notes']))
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest)
        self.assertFalse(self.dest.exists())
        result=td.safe_export(self.src,self.dest,delimiter='comma')
        self.assertEqual(result['records_written'],3)
        self.assertEqual(self.output_rows()[1],['alice','PRIVATE_ONE;part1\nPRIVATE_TWO;part2'])
    def test_nul_cells_refuse_export(self):
        self.text('a,b\nfoo\x00,x\n');r=self.audit(encoding='utf-8',delimiter='comma');self.assertEqual(r['nul_cells'],1)
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,encoding='utf-8',delimiter='comma')
    def test_limit_incomplete_and_export_refused(self):
        self.rows([['a','b'],['x','y'],['z','w']]);r=self.audit(max_rows=2);self.assertFalse(r['complete']);self.assertIn('row-limit',[x['code'] for x in r['errors']]);
        with self.assertRaises(td.InputError):td.safe_export(self.src,self.dest,delimiter='comma',max_rows=2)
        with self.assertRaises(td.InputError):self.audit(max_bytes=1)
    def test_no_header_counts_all_rows(self):
        self.text('a,b\na,b\n');r=self.audit(header=False);self.assertEqual(r['data_rows'],2);self.assertEqual(r['duplicate_occurrences'],1)
    def test_cancel(self):
        self.rows([['a','b'],['x','y']]);event=threading.Event();event.set()
        with self.assertRaises(td.Cancelled):self.audit(cancel=event)
        with self.assertRaises(td.Cancelled):td.safe_export(self.src,self.dest,delimiter='comma',cancel=event)
        self.assertFalse(self.dest.exists())
    def test_change_during_audit(self):
        self.rows([['a','b'],['x','y']]);changed=[]
        def progress(n):
            if not changed:self.src.write_text('new,shape\n');changed.append(True)
        r=self.audit(progress=progress);self.assertFalse(r['complete']);self.assertIn('source-changed',[x['code'] for x in r['errors']])
    def test_fallback_exclusive_export(self):
        self.rows([['a','b'],['x','y']]);
        with mock.patch('tabledoctor.os.link',side_effect=OSError('unsupported')):td.safe_export(self.src,self.dest,delimiter='comma')
        self.assertEqual(self.output_rows(),[['a','b'],['x','y']]);self.assertFalse(list(self.root.glob('.tabledoctor-*')))
    def test_cli_report_no_values_and_explicit_preview(self):
        self.rows([['secret-header','b'],['private-demo','x']]);a=self.cli('audit','--json');self.assertEqual(a.returncode,0,a.stderr);self.assertNotIn('secret-header',a.stdout);self.assertNotIn('private-demo',a.stdout);self.assertIn('private-demo',self.cli('audit','--json','--preview-values').stdout)
    def test_cli_export(self):
        self.rows([['a','b'],['=1','z']]);r=self.cli('export','--output',self.dest,'--delimiter','comma');self.assertEqual(r.returncode,0,r.stderr);self.assertEqual(self.output_rows()[1][0],"'=1")
    def test_empty_file_incomplete(self):self.text('');self.assertFalse(self.audit()['complete'])

try:import tkinter as tk;import gui
except ImportError:tk=gui=None

@unittest.skipIf(gui is None,'Tk not installed')
class GuiTest(unittest.TestCase):
    def test_gui_actual_audit_when_display_available(self):
        import time
        try:root=tk.Tk()
        except tk.TclError as exc:self.skipTest('No native display: '+str(exc))
        try:
            with tempfile.TemporaryDirectory() as name:
                src=Path(name)/'input.csv';src.write_text('a,b\nprivate-demo,1\n');app=gui.App(root);app.source=src;app.start_audit();deadline=time.monotonic()+10
                while time.monotonic()<deadline and app.report is None:root.update();time.sleep(.02)
                self.assertEqual(app.report['records'],2);self.assertNotIn('private-demo',app.overview.get('1.0','end'));app.worker.join(2)
        finally:root.destroy()

if __name__=='__main__':unittest.main()

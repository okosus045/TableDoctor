#!/usr/bin/env python3
"""Local CSV/TSV quality audit and explicit normalized-copy export."""
from __future__ import annotations

import argparse
import codecs
from collections import Counter
import csv
from datetime import date
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import sys
import tempfile
import threading
from typing import Optional,Callable
import unicodedata

VERSION='0.1.0'
ENCODINGS=('auto','utf-8','utf-8-sig','utf-16','utf-16-le','utf-16-be','utf-32','cp1251','cp1252','latin-1')
DELIMITERS={'comma':',','tab':'\t','semicolon':';','pipe':'|'}
MAX_BYTES=128*1024*1024
MAX_ROWS=200_000
MAX_COLUMNS=1024
MAX_FIELD=1024*1024
MAX_ISSUES=500
SAMPLE_BYTES=64*1024
INT_RE=re.compile(r'^[+-]?[0-9]+$')
DEC_RE=re.compile(r'^[+-]?(?:(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)$')
DATE_RE=re.compile(r'^\d{4}-\d{2}-\d{2}$')

class Cancelled(Exception):pass
class InputError(Exception):pass


def check_cancel(cancel):
    if cancel is not None and cancel.is_set():raise Cancelled('Operation cancelled')


def signature(attrs):return (attrs.st_dev,attrs.st_ino,attrs.st_size,attrs.st_mtime_ns,attrs.st_ctime_ns)

def check_input(path:Path,max_bytes=MAX_BYTES):
    attrs=path.stat()
    if not stat.S_ISREG(attrs.st_mode):raise InputError('Select a regular CSV/TSV file.')
    if attrs.st_size>max_bytes:raise InputError(f'File exceeds configured byte limit ({max_bytes:,} bytes).')
    return signature(attrs)


def cell_type(value:str)->str:
    s=value.strip()
    if not s:return 'empty'
    if s.casefold() in ('true','false'):return 'boolean-like'
    if INT_RE.fullmatch(s):return 'integer-like'
    if DEC_RE.fullmatch(s):return 'decimal-like'
    if DATE_RE.fullmatch(s):
        try:date.fromisoformat(s);return 'ISO-date-like'
        except ValueError:pass
    return 'text-like'


def formula_risky(value:str)->bool:
    if not value:return False
    if value[0] in '\t\r\n':return True
    i=0
    while i<len(value) and (value[i].isspace() or unicodedata.category(value[i]) in ('Cf','Cc')):
        if value[i] in '\t\r\n':return True
        i+=1
    return i<len(value) and value[i] in '=+-@＝＋－＠'


def escaped_cell(value:str)->str:
    return "'"+value if formula_risky(value) else value


def row_digest(row:list[str])->bytes:
    h=hashlib.sha256()
    for value in row:
        data=value.encode('utf-8')
        h.update(len(data).to_bytes(8,'big'));h.update(data)
    return h.digest()


def detect_format(path:Path,encoding='auto',delimiter='auto',max_bytes=MAX_BYTES)->dict:
    sig=check_input(path,max_bytes)
    if encoding not in ENCODINGS:raise ValueError('Unsupported encoding option.')
    if delimiter!='auto' and delimiter not in DELIMITERS:raise ValueError('Unsupported delimiter option.')
    with path.open('rb') as f:raw=f.read(SAMPLE_BYTES)
    bom=None
    for mark,enc in ((codecs.BOM_UTF32_LE,'utf-32'),(codecs.BOM_UTF32_BE,'utf-32'),(codecs.BOM_UTF8,'utf-8-sig'),(codecs.BOM_UTF16_LE,'utf-16'),(codecs.BOM_UTF16_BE,'utf-16')):
        if raw.startswith(mark):bom=enc;break
    if encoding=='auto':
        chosen=bom or 'utf-8';evidence='Byte-order mark' if bom else 'Sample decodes as UTF-8 (not proof of intended encoding).'
        if not bom and b'\x00' in raw:raise InputError('NUL bytes in BOM-less sample; select the known encoding (e.g. UTF-16 LE/BE).')
    else:chosen=encoding;evidence='User-selected encoding.'
    try:
        decoder=codecs.getincrementaldecoder(chosen)(errors='strict');sample=decoder.decode(raw,final=len(raw)<SAMPLE_BYTES)
    except UnicodeError as exc:
        raise InputError('Sample cannot be decoded with the selected encoding. For legacy data, choose a known encoding such as CP1251 or CP1252.') from exc
    candidates={}
    csv.field_size_limit(MAX_FIELD)
    for name,char in DELIMITERS.items():
        widths=[]
        try:
            reader=csv.reader(io.StringIO(sample,newline=''),delimiter=char,strict=False)
            for i,row in enumerate(reader):
                if i>=40:break
                if row:widths.append(len(row))
        except csv.Error:pass
        counts=Counter(widths)
        multi=[(n,width) for width,n in counts.items() if width>1]
        if multi:
            support,width=max(multi);ratio=support/max(1,len(widths))
            candidates[name]={'rows_sampled':len(widths),'modal_columns':width,'matching_rows':support,'consistency':round(ratio,3)}
        else:candidates[name]={'rows_sampled':len(widths),'modal_columns':1 if widths else 0,'matching_rows':len(widths),'consistency':1.0 if widths else 0.0}
    notes=[]
    if delimiter=='auto':
        eligible=[(name,c) for name,c in candidates.items() if c['modal_columns']>1]
        if not eligible:chosen_delim='comma';notes.append('No multi-column delimiter found in sample; defaulting to comma. Select delimiter if needed.')
        else:
            # A consistent multi-column shape outvotes incidental punctuation. Do not use any row values in evidence.
            ranked=sorted(eligible,key=lambda item:(item[1]['matching_rows'],item[1]['consistency'],item[1]['modal_columns']),reverse=True)
            chosen_delim=ranked[0][0]
            # Quoted multiline fields can be split into extra apparent records
            # by another delimiter; high support alone cannot disambiguate.
            plausible=[name for name,c in eligible if c['matching_rows']>=1 and c['consistency']>=0.9]
            if len(plausible)>1:
                notes.append('Multiple plausible delimiters in sample; choose the source delimiter explicitly before export.')
            if len(ranked)>1 and (ranked[0][1]['matching_rows'],ranked[0][1]['consistency'])==(ranked[1][1]['matching_rows'],ranked[1][1]['consistency']):
                notes.append('Multiple plausible delimiters in sample; manually confirm the chosen format before export.')
            if ranked[0][1]['matching_rows']<2:notes.append('Only one multi-column sample record; delimiter confidence is limited.')
    else:chosen_delim=delimiter
    return {'encoding':chosen,'encoding_evidence':evidence,'delimiter':chosen_delim,'delimiter_requested':delimiter,'delimiter_candidates':candidates,'notes':notes,
            'sample_bytes':len(raw),'source_bytes':sig[2]}


def new_column(index):return {'column':index,'empty':0,'absent':0,'nonempty':0,'types':Counter(),'formula_risk':0}


def audit(path:Path,encoding='auto',delimiter='auto',header=True,max_rows=MAX_ROWS,max_bytes=MAX_BYTES,
          cancel=None,progress:Optional[Callable[[int],None]]=None)->dict:
    check_cancel(cancel)
    if not 1<=max_rows<=1_000_000:raise ValueError('Row limit must be 1–1,000,000.')
    initial=check_input(path,max_bytes);fmt=detect_format(path,encoding,delimiter,max_bytes)
    records=0;data_rows=0;width=None;ragged_count=0;short_count=0;long_count=0;length_errors=[];duplicates=0;dup_groups=0;seen={};formula_risk=0;header_formula=0;nul_cells=0;columns=[];errors=[];complete=True
    csv.field_size_limit(MAX_FIELD)
    try:
        with path.open('r',encoding=fmt['encoding'],newline='',errors='strict') as f:
            reader=csv.reader(f,delimiter=DELIMITERS[fmt['delimiter']],strict=True)
            try:
                for row in reader:
                    check_cancel(cancel)
                    if records>=max_rows:
                        complete=False;errors.append({'code':'row-limit','record':records+1,'message':'Row limit reached; audit is incomplete.'});break
                    records+=1
                    if progress and records%1000==1:progress(records)
                    if len(row)>MAX_COLUMNS:
                        complete=False;errors.append({'code':'column-limit','record':records,'message':'Record exceeds 1,024 columns; audit stopped.'});break
                    if width is None:
                        width=len(row);columns=[new_column(i+1) for i in range(width)]
                        if width==0:
                            complete=False;errors.append({'code':'empty-first-record','record':records,'message':'First record is blank. Expected column width cannot be established.'});break
                    row_formula=sum(formula_risky(value) for value in row);formula_risk+=row_formula
                    nul_cells+=sum('\x00' in value for value in row)
                    if header and records==1:
                        header_formula=row_formula;continue
                    data_rows+=1
                    if len(row)!=width:
                        ragged_count+=1;short_count+=len(row)<width;long_count+=len(row)>width
                        if len(length_errors)<MAX_ISSUES:length_errors.append({'record':records,'physical_line_end':reader.line_num,'expected':width,'actual':len(row)})
                    digest=row_digest(row);prior=seen.get(digest,0);seen[digest]=prior+1
                    if prior:duplicates+=1
                    if prior==1:dup_groups+=1
                    for i,c in enumerate(columns):
                        if i>=len(row):c['absent']+=1;continue
                        value=row[i];kind=cell_type(value)
                        if kind=='empty':c['empty']+=1
                        else:c['nonempty']+=1;c['types'][kind]+=1
                        if formula_risky(value):c['formula_risk']+=1
            except csv.Error:
                complete=False;errors.append({'code':'csv-syntax','physical_line_end':reader.line_num,'message':'CSV parser rejected quoting/field length; audit is incomplete.'})
    except UnicodeError:
        complete=False;errors.append({'code':'encoding','message':'A record could not be decoded using selected encoding; audit is incomplete.'})
    try:
        if signature(path.stat())!=initial:
            complete=False;errors.append({'code':'source-changed','message':'Source file changed during audit; retry.'})
    except OSError:
        complete=False;errors.append({'code':'source-changed','message':'Source file no longer available; retry.'})
    if records==0:
        complete=False;errors.append({'code':'empty-file','message':'No records to audit.'})
    for c in columns:
        c['types']=dict(c['types']);families={('number-like' if key in ('integer-like','decimal-like') else key) for key in c['types']}
        c['mixed_type_families']=len(families)>1
        c['all_observed_empty']=data_rows>0 and c['nonempty']==0 and c['empty']>0
        c['all_data_absent']=data_rows>0 and c['absent']==data_rows
    return {'version':VERSION,'format':fmt,'header':header,'complete':complete,'records':records,'data_rows':data_rows,'expected_columns':width or 0,
            'ragged_records':ragged_count,'short_records':short_count,'long_records':long_count,'row_length_issues':length_errors,
            'row_length_issues_truncated':ragged_count>len(length_errors),'duplicate_occurrences':duplicates,'duplicate_groups':dup_groups,
            'columns':columns,'empty_columns':[c['column'] for c in columns if c['all_observed_empty']], 'absent_columns':[c['column'] for c in columns if c['all_data_absent']], 'mixed_type_columns':[c['column'] for c in columns if c['mixed_type_families']],
            'formula_risk_cells':formula_risk,'formula_risk_header_cells':header_formula,'nul_cells':nul_cells,'errors':errors}


def preview_values(path:Path,encoding:str,delimiter:str,limit=8,cancel=None)->list[list[str]]:
    """Explicit sensitive preview only; not included in regular audit/report."""
    check_cancel(cancel)
    check_input(path)
    csv.field_size_limit(MAX_FIELD)
    rows=[]
    with path.open('r',encoding=encoding,newline='',errors='strict') as f:
        reader=csv.reader(f,delimiter=DELIMITERS[delimiter],strict=True)
        for row in reader:
            check_cancel(cancel)
            rows.append([value[:200]+('…' if len(value)>200 else '') for value in row[:20]])
            if len(rows)>=limit:break
    return rows


def safe_export(source:Path,dest:Path,encoding='auto',delimiter='auto',header=True,
                out_delimiter='comma',out_encoding='utf-8-sig',formula='escape',ragged='reject',max_rows=MAX_ROWS,max_bytes=MAX_BYTES,cancel=None,progress=None)->dict:
    if out_delimiter not in DELIMITERS or out_encoding not in ('utf-8','utf-8-sig'):raise ValueError('Unsupported output format.')
    if formula not in ('escape','preserve') or ragged not in ('reject','preserve','pad-short'):raise ValueError('Unsupported export policy.')
    if source.resolve()==dest.resolve() or dest.exists() or dest.is_symlink():raise InputError('Output must be a new file, not the source or an existing path.')
    initial=check_input(source,max_bytes);report=audit(source,encoding,delimiter,header,max_rows,max_bytes,cancel,progress)
    if not report['complete']:raise InputError('Audit incomplete; export refused. Fix encoding/CSV syntax/limits first.')
    if report['nul_cells']:
        raise InputError('NUL bytes detected in cells; normalized export refused without silently altering data.')
    if delimiter=='auto' and report['format']['notes']:
        raise InputError('Delimiter detection had limited confidence; choose the source delimiter explicitly before export.')
    if signature(source.stat())!=initial:raise InputError('Source changed during export preflight.')
    if report['ragged_records'] and ragged=='reject':raise InputError('Ragged rows detected. Choose explicit preserve or pad-short policy.')
    if ragged=='pad-short' and report['long_records']:raise InputError('Long rows cannot be padded safely. No values are ever truncated.')
    stage=None;written=0;escaped=0;padded=0;dest_created=None
    try:
        # Stage a fully parsed output in the chosen destination directory, then publish exclusively.
        with tempfile.NamedTemporaryFile(mode='w',encoding=out_encoding,newline='',dir=dest.parent,prefix='.tabledoctor-',suffix='.tmp',delete=False) as out:
            stage=Path(out.name);writer=csv.writer(out,delimiter=DELIMITERS[out_delimiter],quoting=csv.QUOTE_ALL,lineterminator='\r\n')
            with source.open('r',encoding=report['format']['encoding'],newline='',errors='strict') as f:
                reader=csv.reader(f,delimiter=DELIMITERS[report['format']['delimiter']],strict=True)
                for row in reader:
                    check_cancel(cancel)
                    written+=1
                    if written>report['records'] or len(row)>MAX_COLUMNS:raise InputError('Source shape changed during export.')
                    if ragged=='pad-short':
                        if len(row)>report['expected_columns']:raise InputError('Source shape changed during export.')
                        if len(row)<report['expected_columns']:padded+=1;row=row+['']*(report['expected_columns']-len(row))
                    elif ragged=='reject' and len(row)!=report['expected_columns']:raise InputError('Source shape changed during export.')
                    if formula=='escape':
                        escaped+=sum(formula_risky(value) for value in row);row=[escaped_cell(value) for value in row]
                    writer.writerow(row)
                    if progress and written%1000==1:progress(written)
            out.flush();os.fsync(out.fileno())
        if written!=report['records'] or signature(source.stat())!=initial:raise InputError('Source changed while exporting; no output published.')
        check_cancel(cancel)
        try:
            os.link(stage,dest)  # Atomic no-overwrite publication where supported.
        except FileExistsError:raise InputError('Output appeared during export; not overwritten.')
        except OSError:
            # Some removable filesystems lack hard links. Exclusive creation still prevents overwrite.
            with stage.open('rb') as inp, dest.open('xb') as out:
                identity=os.fstat(out.fileno());dest_created=(identity.st_dev,identity.st_ino)
                while True:
                    check_cancel(cancel);chunk=inp.read(1024*1024)
                    if not chunk:break
                    out.write(chunk)
                out.flush();os.fsync(out.fileno())
            dest_created=None
        return {'records_written':written,'formula_policy':formula,'formula_cells_escaped':escaped,'formula_risk_cells_detected':report['formula_risk_cells'],
                'ragged_policy':ragged,'rows_padded':padded,'output_encoding':out_encoding,'output_delimiter':out_delimiter,
                'note':'Apostrophe escaping is a mitigation, not a guarantee of spreadsheet behavior.' if formula=='escape' else 'Formula-like cells were preserved, not made safe for spreadsheets.'}
    finally:
        cleanup_failed=False
        if stage is not None:
            try:stage.unlink()
            except OSError:cleanup_failed=True
        if dest_created is not None:
            # Remove only the new partial output if it still refers to our created file.
            try:
                attrs=dest.lstat()
                if (attrs.st_dev,attrs.st_ino)==dest_created and attrs.st_ino!=0:dest.unlink()
                else:cleanup_failed=True
            except OSError:cleanup_failed=True
        if cleanup_failed:raise InputError('Export cleanup could not be verified; inspect the output directory for a new staging/partial file.')


def printable(value:str)->str:
    return ''.join(ch if not unicodedata.category(ch).startswith('C') else f'\\u{ord(ch):04x}' for ch in value)


def main(argv=None):
    if hasattr(sys.stdout,'reconfigure'):sys.stdout.reconfigure(errors='replace')
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--version',action='version',version=VERSION);sub=p.add_subparsers(dest='operation',required=True)
    def common(parser):
        parser.add_argument('--file',required=True,type=Path);parser.add_argument('--encoding',choices=ENCODINGS,default='auto');parser.add_argument('--delimiter',choices=['auto',*DELIMITERS],default='auto');parser.add_argument('--no-header',action='store_true');parser.add_argument('--max-rows',type=int,default=MAX_ROWS);parser.add_argument('--max-mib',type=int,default=128)
    a=sub.add_parser('audit');common(a);a.add_argument('--json',action='store_true',help='Aggregate report only, no row values or headers');a.add_argument('--preview-values',action='store_true',help='Explicitly show private first rows; never included by default')
    e=sub.add_parser('export');common(e);e.add_argument('--output',type=Path,required=True);e.add_argument('--out-delimiter',choices=DELIMITERS,default='comma');e.add_argument('--out-encoding',choices=['utf-8','utf-8-sig'],default='utf-8-sig');e.add_argument('--formula',choices=['escape','preserve'],default='escape');e.add_argument('--ragged',choices=['reject','preserve','pad-short'],default='reject')
    args=p.parse_args(argv)
    if not 1<=args.max_mib<=1024:p.error('max-mib must be 1–1024')
    try:
        if args.operation=='export':
            if args.formula=='preserve':print('Warning: spreadsheet formula-like values will be preserved.',file=sys.stderr)
            result=safe_export(args.file,args.output,args.encoding,args.delimiter,not args.no_header,args.out_delimiter,args.out_encoding,args.formula,args.ragged,args.max_rows,args.max_mib*1024*1024)
            print(json.dumps(result,ensure_ascii=True,indent=2));return 0
        report=audit(args.file,args.encoding,args.delimiter,not args.no_header,args.max_rows,args.max_mib*1024*1024)
        if args.preview_values:
            print('Warning: explicitly requested private row values in output.',file=sys.stderr)
            report['explicit_preview']=preview_values(args.file,report['format']['encoding'],report['format']['delimiter'])
        if args.json:print(json.dumps(report,ensure_ascii=True,indent=2))
        else:
            print(f"Encoding: {report['format']['encoding']} | Delimiter: {report['format']['delimiter']}")
            print(f"{report['records']} records, {report['expected_columns']} columns, {report['ragged_records']} ragged, {report['duplicate_occurrences']} duplicate occurrence(s)")
            print(f"Empty columns: {report['empty_columns']}; mixed type families: {report['mixed_type_columns']}; formula-like cells: {report['formula_risk_cells']}")
            for note in report['format']['notes']:print('Format note: '+note)
            for err in report['errors']:print('Error: '+err['message'])
            if args.preview_values:print(json.dumps(report['explicit_preview'],ensure_ascii=True))
        return 0 if report['complete'] and not report['ragged_records'] else 1
    except (InputError,ValueError,OSError,UnicodeError,csv.Error) as err:print('TableDoctor: '+str(err),file=sys.stderr);return 2
    except KeyboardInterrupt:return 130

if __name__=='__main__':raise SystemExit(main())

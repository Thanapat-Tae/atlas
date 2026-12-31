#requires -Version 7.2
# SEC-1 negative controls. Generate only, never open a document in an app
# or a parser. These checks cannot establish extraction or location recall.
param([Parameter(Mandatory)][string]$Engine,[Parameter(Mandatory)][string]$Folder)
$ErrorActionPreference='Stop'
$null=New-Item -ItemType Directory -Path $Folder
$needle='AtlasCanary3457'
[IO.File]::WriteAllText("$Folder/plain.txt","First line.`n$needle")
[IO.File]::WriteAllBytes("$Folder/broken.pptx",[byte[]](80,75,3,4))
[IO.File]::WriteAllBytes("$Folder/mismatch.docx",[Text.Encoding]::ASCII.GetBytes("%PDF-1.4 $needle"))
# Minimal inline-string workbook with a known cell.
$zip=[IO.Compression.ZipFile]::Open("$Folder/book.xlsx",'Create')
try{
    $parts=@{
        '[Content_Types].xml'='<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>'
        '_rels/.rels'='<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>'
        'xl/workbook.xml'='<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Q3" sheetId="1" r:id="rId1"/></sheets></workbook>'
        'xl/_rels/workbook.xml.rels'='<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>'
        'xl/worksheets/sheet1.xml'='<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="19"><c r="F19" t="inlineStr"><is><t>'+$needle+'</t></is></c></row></sheetData></worksheet>'
    }
    foreach($part in $parts.Keys){
        $stream=[IO.StreamWriter]::new($zip.CreateEntry($part).Open())
        try{$stream.Write($parts[$part])}finally{$stream.Dispose()}
    }
}finally{$zip.Dispose()}
# ASCII PDF. Page objects 4..40 share resources. Only page 37 has content.
$kids=(4..40 | ForEach-Object {"$_ 0 R"}) -join ' '
$ops="BT /F1 14 Tf 40 700 Td ($needle) Tj ET"
$objects=@(
    '<< /Type /Catalog /Pages 2 0 R >>'
    "<< /Type /Pages /Count 37 /Kids [$kids] >>"
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'
    foreach($i in 1..37){
        $ref=if($i -eq 37){'/Contents 41 0 R'}else{''}
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 3 0 R >> >> $ref >>"
    }
    "<< /Length $($ops.Length) >>`nstream`n$ops`nendstream"
)
$pdf="%PDF-1.4`n"
$xref="xref`n0 42`n0000000000 65535 f`r`n"
$id=1
foreach($obj in $objects){
    $xref+=("{0:0000000000} 00000 n`r`n" -f $pdf.Length)
    $pdf+="$id 0 obj`n$obj`nendobj`n"
    $id++
}
$pdf+=$xref+"trailer`n<< /Root 1 0 R /Size 42 >>`nstartxref`n$($pdf.Length)`n%%EOF`n"
[IO.File]::WriteAllText("$Folder/pages.pdf",$pdf,[Text.Encoding]::ASCII)
$doctor=& $Engine doctor --json | ConvertFrom-Json
if($LASTEXITCODE -ne 4 -or $doctor.reason -ne 'SANDBOX_UNVERIFIED'){throw 'SEC-1 doctor'}
foreach($ext in 'pdf','xlsx','txt','docx','pptx'){
    $result=& $Engine search $Folder "ext:$ext" --json | ConvertFrom-Json
    if($LASTEXITCODE -or $result.total -ne 1 -or $result.content_state -ne 'skipped'){throw 'EXT-4'}
    $blocked=& $Engine search $Folder "content:$needle ext:$ext" --json | ConvertFrom-Json
    if($LASTEXITCODE -ne 2 -or $blocked.reason -ne 'SANDBOX_UNVERIFIED' -or $blocked.paths -or $blocked.location){throw 'SEC-1'}
    "PASS SEC-1 $ext names only, no content or location"
}
$result=& $Engine search $Folder $needle --json | ConvertFrom-Json
if($LASTEXITCODE -ne 1 -or $result.paths){throw 'SEC-1 default search'}
'PASS SEC-1 no implicit text hits. PDF page 37 and Q3!F19 extraction unverified.'

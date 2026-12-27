<#
.SYNOPSIS
Read-only assertions over logs from the project's synthetic own-window fixture.
.DESCRIPTION
Source-only; no live application queries, input, screenshots or native state
changes. Reads only named qa-native-desktops fixture CSV files in the local
fixture temp directory. Manual marker ordinals delimit a controlled interval.
A PASS covers only the selected evidence, not the actual Task View count,
absence of sub-sample animations, or every native restore result.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)]
    [switch] $DisposableVm,
    [Parameter(Mandatory=$true)]
    [ValidateSet('NativeSwitch','RestorePlacement')]
    [string] $Case,
    [Parameter(Mandatory=$true)]
    [ValidatePattern('^[A-Za-z0-9_-]{1,24}-[0-9]+-[a-fA-F0-9]{32}\.csv$')]
    [string] $LogName,
    [Parameter(Mandatory=$true)]
    [ValidateRange(1,10000)]
    [int] $StartManual,
    [Parameter(Mandatory=$true)]
    [ValidateRange(1,10000)]
    [int] $EndManual,
    [ValidatePattern('^[A-Za-z0-9_-]{1,24}-[0-9]+-[a-fA-F0-9]{32}\.csv$')]
    [string] $OtherLogName,
    [ValidateRange(1,10000)]
    [int] $OtherManual = 1
)
$ErrorActionPreference='Stop'
if(-not $DisposableVm -or $env:OS -ne 'Windows_NT'){
    throw 'Only use in an authorized disposable Windows QA VM.'
}
if($EndManual -le $StartManual){throw 'Use two distinct, ordered manual marker ordinals.'}
if($Case -ne 'NativeSwitch' -and $OtherLogName){throw 'OtherLogName is for NativeSwitch only.'}
$dir=Join-Path ([IO.Path]::GetTempPath()) 'Hoek-native-qa'
if((Get-Item -LiteralPath $dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint){
    throw 'Fixture log directory is a reparse point.'
}
$header=@('utc','reason','label','pid','hwnd','placement_ok','show_cmd',
    'normal_left','normal_top','normal_right','normal_bottom','rect_ok',
    'screen_left','screen_top','screen_right','screen_bottom','iconic','visible',
    'cloak_hresult','cloak_flags','desktop_hresult','desktop_guid','current_hresult','on_current')
function Read-Fixture([string]$Name){
    if($Name -notmatch '^[A-Za-z0-9_-]{1,24}-[0-9]+-[a-fA-F0-9]{32}\.csv$'){
        throw 'Not an exact synthetic fixture log filename.'
    }
    $path=Join-Path $dir $Name
    $item=Get-Item -LiteralPath $path -Force
    if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
       $item.Length -le 0 -or $item.Length -gt 2097152){
        throw 'Invalid or oversized fixture log.'
    }
    $firstLine=Get-Content -LiteralPath $path -TotalCount 1
    if($firstLine -cne ($header -join ',')){throw 'Unexpected fixture log schema.'}
    $rows=@(Import-Csv -LiteralPath $path)
    if($rows.Count -lt 1 -or $rows.Count -gt 10000){throw 'Fixture observation count out of bounds.'}
    $identity=$rows[0]
    if($identity.label -notmatch '^[A-Za-z0-9_-]{1,24}$' -or
       $identity.pid -notmatch '^[0-9]+$' -or $identity.hwnd -notmatch '^0x[0-9A-Fa-f]+$'){
        throw 'Invalid fixture identity.'
    }
    $previous=[DateTimeOffset]::MinValue
    foreach($row in $rows){
        if($row.label -cne $identity.label -or $row.pid -cne $identity.pid -or $row.hwnd -cne $identity.hwnd){
            throw 'Fixture identity changed inside the selected source log.'
        }
        if($row.reason -notin @('shown','manual','sample','resize','move','visible','closing')){
            throw 'Unknown fixture row reason.'
        }
        $stamp=[DateTimeOffset]::MinValue
        if(-not [DateTimeOffset]::TryParse($row.utc,[ref]$stamp) -or $stamp -lt $previous){
            throw 'Fixture UTC timestamps are invalid or out of order.'
        }
        $previous=$stamp
    }
    return ,$rows
}
function Marker([object[]]$Rows,[int]$Ordinal){
    $found=0
    for($i=0;$i -lt $Rows.Count;$i++){
        if($Rows[$i].reason -eq 'manual'){
            $found++
            if($found -eq $Ordinal){return $i}
        }
    }
    throw "Manual marker $Ordinal missing. Click Record own state in the fixture."
}
function Membership([object]$Row){
    $guid=[Guid]::Empty
    if($Row.desktop_hresult -ne '0x00000000' -or $Row.current_hresult -ne '0x00000000' -or
       $Row.on_current -notin @('0','1') -or -not [Guid]::TryParse($Row.desktop_guid,[ref]$guid) -or
       $guid -eq [Guid]::Empty){
        throw 'BLOCKED: public membership query did not establish the fixture desktop.'
    }
    return $guid
}
function Placement([object]$Row,[bool]$IncludeScreen){
    if($Row.placement_ok -ne '1' -or $Row.show_cmd -notmatch '^[0-9]+$' -or
       $Row.iconic -notin @('0','1') -or $Row.visible -notin @('0','1')){
        throw 'BLOCKED: own fixture placement/state query unavailable.'
    }
    $keys=@('normal_left','normal_top','normal_right','normal_bottom')
    if($IncludeScreen){
        if($Row.rect_ok -ne '1'){throw 'BLOCKED: own fixture screen-rectangle query unavailable.'}
        $keys+=@('screen_left','screen_top','screen_right','screen_bottom')
    }
    $out=New-Object 'System.Collections.Generic.List[string]'
    $out.Add($Row.show_cmd);$out.Add($Row.iconic);$out.Add($Row.visible)
    foreach($key in $keys){
        $n=0
        if(-not [int]::TryParse($Row.$key,[ref]$n)){
            throw 'BLOCKED: invalid fixture rectangle observation.'
        }
        $out.Add($n.ToString([Globalization.CultureInfo]::InvariantCulture))
    }
    return ($out -join ',')
}
function Cloak([object]$Row){
    if($Row.cloak_hresult -ne '0x00000000' -or $Row.cloak_flags -notmatch '^[0-9]+$'){
        throw 'BLOCKED: own DWM cloak state unavailable.'
    }
    return [int]$Row.cloak_flags
}
function True-Active([object]$Row){
    if($Row.on_current -ne '1' -or $Row.iconic -ne '0' -or $Row.visible -ne '1' -or (Cloak $Row) -ne 0){
        throw 'FAIL: expected a visible noniconic fixture on the real active native desktop.'
    }
}

try{
    $rows=Read-Fixture $LogName
    $start=Marker $rows $StartManual
    $end=Marker $rows $EndManual
    $a=$rows[$start];$b=$rows[$end]
    $guidA=Membership $a;$guidB=Membership $b

    if($Case -eq 'NativeSwitch'){
        True-Active $a;True-Active $b
        $baseline=Placement $a $false
        $seenInactive=$false;$seenShellCloaked=$false
        for($i=$start;$i -le $end;$i++){
            $row=$rows[$i]
            if((Membership $row) -ne $guidA){throw 'FAIL: the stationary fixture changed its real native desktop membership.'}
            if($row.iconic -ne '0' -or $row.visible -ne '1'){
                throw 'FAIL: a normally visible, non-parked fixture became iconic or hidden during the switch.'
            }
            if((Placement $row $false) -ne $baseline){
                throw 'FAIL: the stationary fixture normal placement/show state changed during the switch.'
            }
            $cloaked=Cloak $row
            if($row.on_current -eq '0'){
                $seenInactive=$true
                if(($cloaked -band 2) -eq 0){
                    # DWM and public membership may briefly lag during the
                    # native compositor transition. Do not call that proof of
                    # a fake switch, but require a settled shell-cloaked row.
                    continue
                }
                $seenShellCloaked=$true
            }
        }
        if(-not $seenInactive -or -not $seenShellCloaked){
            throw 'BLOCKED: interval lacks a settled real inactive/shell-cloaked observation. Wait on the other desktop longer and repeat.'
        }
        if($guidA -ne $guidB){throw 'FAIL: starting and ending native desktop GUID differ.'}
        if($OtherLogName){
            if($OtherLogName -ceq $LogName){throw 'OtherLogName must be a distinct fixture.'}
            $other=Read-Fixture $OtherLogName
            $otherRow=$other[(Marker $other $OtherManual)]
            $otherGuid=Membership $otherRow;True-Active $otherRow
            if($otherGuid -eq $guidA){throw 'FAIL: second fixture reports the same real native desktop GUID.'}
            $otherTime=[DateTimeOffset]::Parse($otherRow.utc)
            if($otherTime -lt [DateTimeOffset]::Parse($a.utc) -or $otherTime -gt [DateTimeOffset]::Parse($b.utc)){
                throw 'BLOCKED: other fixture marker is outside the stationary fixture switch interval.'
            }
            $atOther=$null
            for($i=$start;$i -le $end;$i++){
                if([DateTimeOffset]::Parse($rows[$i].utc) -le $otherTime){$atOther=$rows[$i]}else{break}
            }
            if($null -eq $atOther -or $atOther.on_current -ne '0' -or ((Cloak $atOther) -band 2) -eq 0){
                throw 'BLOCKED: stationary fixture was not last observed on a shell-cloaked inactive desktop at the other fixture marker.'
            }
            Write-Host 'PASS: distinct fixture native desktop membership observed (slot number/count still manual).'
        }
        Write-Host 'PASS: stationary fixture membership, normal placement, no observed minimize/hidden transition and real inactive shell-cloak evidence.'
        Write-Host 'Manual Task View count/order/activation and visual transition checks are still required.'
    }else{
        True-Active $a;True-Active $b
        if($guidA -ne $guidB){throw 'FAIL: fixture native desktop membership changed during restoration.'}
        if((Placement $a $true) -ne (Placement $b $true)){
            throw 'FAIL: normal placement/show state or observed screen rectangle differs from baseline.'
        }
        Write-Host 'PASS: fixture placement/visibility/native membership restored (only for unchanged topology and DPI, with no user move).'
        Write-Host 'Manual minimized/pinned window, other monitor, taskbar, panel, and recovery-journal checks still required.'
    }
    exit 0
}catch{
    $message=$_.Exception.Message
    if($message.StartsWith('FAIL:')){Write-Host $message;exit 1}
    if($message.StartsWith('BLOCKED:')){Write-Host $message;exit 2}
    # Avoid echoing raw fixture identities or arbitrary data to a report.
    Write-Host 'BLOCKED: missing, malformed or ambiguous synthetic fixture evidence. Inspect local test inputs and rerun.'
    exit 2
}

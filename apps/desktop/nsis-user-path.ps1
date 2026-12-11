param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidateSet('add', 'remove')][string]$Action
)

$ErrorActionPreference = 'Stop'
$Directory = [IO.Path]::GetFullPath($Directory)
if ($Directory.Contains(';')) {
    throw 'A directory containing a semicolon cannot be added to PATH.'
}

# Read without expanding variables like %USERPROFILE% and retain the registry value's type.
$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
try {
    $old = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $kind = if ($null -eq $old) { [Microsoft.Win32.RegistryValueKind]::ExpandString } else { $key.GetValueKind('Path') }
    if ($kind -notin 'String', 'ExpandString') {
        throw 'The user PATH is not a string.'
    }
    $entries = @(if ($old) { $old.Split(';') })
    if ($Action -eq 'add') {
        if ($entries -contains $Directory) { return }
        $new = ($entries + $Directory) -join ';'
        $key.SetValue('Path', $new, $kind)
    } elseif ($entries -contains $Directory) {
        $new = ($entries -ne $Directory) -join ';'
        if ($new) {
            $key.SetValue('Path', $new, $kind)
        } else {
            $key.DeleteValue('Path', $false)
        }
    }
} finally {
    $key.Dispose()
}

<?php
$D=sys_get_temp_dir().'/mockbale'; @mkdir($D);
$u=parse_url($_SERVER['REQUEST_URI'],PHP_URL_PATH);
if (preg_match('#^/bot[^/]+/sendDocument$#',$u)) { $id='f'.bin2hex(random_bytes(8)); move_uploaded_file($_FILES['document']['tmp_name'],"$D/$id"); @mkdir("$D/named"); copy("$D/$id","$D/named/".basename($_FILES['document']['name'])); file_put_contents("$D/log", ($_POST['caption']??'')."\n", FILE_APPEND); echo json_encode(['ok'=>true,'result'=>['document'=>['file_id'=>$id]]]); exit; }
if (preg_match('#^/bot[^/]+/getFile$#',$u)) { echo json_encode(['ok'=>true,'result'=>['file_path'=>'d/'.$_POST['file_id']]]); exit; }
if (preg_match('#^/file/bot[^/]+/d/(\w+)$#',$u,$m)) { readfile("$D/".$m[1]); exit; }
echo json_encode(['ok'=>true,'result'=>[]]);

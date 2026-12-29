text-detection.onnx, which finds words, is one of the ocrs models (https://github.com/robertknight/ocrs-models), trained on the
HierText dataset by Google Research. Licensed under CC BY-SA 4.0 (https://creativecommons.org/licenses/by-sa/4.0/).

From https://ocrs-models.s3-accelerate.amazonaws.com/, unchanged:

    a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe  text-detection.onnx

text-recognition.onnx, which reads lines in languages with Latin letters, is latin_PP-OCRv5_mobile_rec of PaddleOCR
(https://github.com/PaddlePaddle/PaddleOCR), by the PaddlePaddle Authors. Licensed under the Apache License 2.0 (LICENSE-APACHE).

From https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx, revision 89d3a50e2c27e2e7cceeab0e944c25c807d5db4f,
unchanged but for the name, which was inference.onnx:

    7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498  text-recognition.onnx

characters.txt has the characters that it knows, from `character_dict` in the inference.yml beside it, one on each line.
